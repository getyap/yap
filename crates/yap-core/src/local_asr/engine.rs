//! ONNX inference for the on-device models: NVIDIA's `nemo128` feature extractor, then either a
//! TDT transducer (Parakeet) or an attention decoder (Cohere). The decoding follows
//! istupakov/onnx-asr (MIT License): https://github.com/istupakov/onnx-asr
use super::ModelArch;
use anyhow::{ensure, Context, Result};
use ort::{
    memory::Allocator,
    session::{HasSelectedOutputs, OutputSelector, RunOptions, Session, SessionOutputs},
    value::{DynValue, Tensor, TensorElementType},
};
use serde::Deserialize;
use std::{fs, path::Path};

pub(super) const SAMPLE_RATE: usize = 16_000;
/// Shorter clips are padded with silence, so the feature extractor always has whole frames.
const MIN_SAMPLES: usize = SAMPLE_RATE / 2;
/// Audio up to this long is transcribed in one go.
const MAX_SAMPLES: usize = 30 * SAMPLE_RATE;
/// Longer audio is cut into pieces of at most this length, at a quiet moment.
const CHUNK_SAMPLES: usize = 28 * SAMPLE_RATE;
/// How far back from the end of a piece to look for that quiet moment.
const CUT_SEARCH_SAMPLES: usize = 8 * SAMPLE_RATE;

/// NeMo's limit on tokens emitted without advancing, which stops a stuck decoder.
const MAX_TOKENS_PER_FRAME: usize = 10;

const COHERE_PROMPT: [&str; 6] = [
    "\u{2581}",
    "<|startofcontext|>",
    "<|startoftranscript|>",
    "<|pnc|>",
    "<|verbatim|>",
    // Detect the language from the audio.
    "<|unklang|>",
];

#[derive(Default, Deserialize)]
#[serde(default)]
struct ModelConfig {
    decoder_layers: Option<usize>,
    decoder_hidden_size: Option<usize>,
    max_sequence_length: Option<usize>,
}

pub(super) struct LoadedAsr {
    preprocessor: Session,
    encoder: Session,
    encoder_outputs: RunOptions<HasSelectedOutputs>,
    decoder: Session,
    decoder_outputs: RunOptions<HasSelectedOutputs>,
    vocab: Vocab,
    kind: Kind,
}

enum Kind {
    Tdt {
        blank: usize,
        /// `[layers, batch, hidden]` of both recurrent states.
        state_shape: [usize; 3],
    },
    Aed {
        prompt: Vec<i64>,
        end: usize,
        max_sequence_length: usize,
        /// `[slots, batch, history, kv_size]` of the empty cache each transcript starts with.
        cache_shape: [usize; 4],
    },
}

impl LoadedAsr {
    pub(super) fn load(dir: &Path, arch: ModelArch) -> Result<Self> {
        let vocab = Vocab::parse(&fs::read_to_string(dir.join("vocab.txt"))?)?;
        let config: ModelConfig = serde_json::from_slice(&fs::read(dir.join("config.json"))?)
            .context("reading config.json")?;
        let logical_cpus = std::thread::available_parallelism().map_or(4, |n| n.get());
        // Half the logical CPUs is about one thread per core, like ONNX Runtime's default.
        let inference_threads = (logical_cpus / 2).clamp(1, 8);
        // Linux keeps the three sessions resident between dictations. The small mel transform
        // does not need its own worker pool in addition to the encoder and decoder pools.
        let feature_threads = if cfg!(target_os = "linux") {
            1
        } else {
            inference_threads
        };
        let preprocessor = session(&dir.join("nemo128.onnx"), feature_threads)?;
        let encoder = session(&dir.join("encoder-model.int8.onnx"), inference_threads)?;
        let (decoder, encoder_outputs, decoder_outputs, kind) = match arch {
            ModelArch::NemoTdt => {
                let decoder = session(
                    &dir.join("decoder_joint-model.int8.onnx"),
                    inference_threads,
                )?;
                // Parakeet Ultra's config leaves these out, but the graph has them.
                let shape = input_shape(&decoder, "input_states_1")?;
                let dimension = |index: usize, configured: Option<usize>| {
                    configured
                        .or_else(|| usize::try_from(*shape.get(index)?).ok())
                        .context("unknown decoder state size")
                };
                let kind = Kind::Tdt {
                    blank: vocab.id("<blk>").unwrap_or(vocab.len() - 1),
                    state_shape: [
                        dimension(0, config.decoder_layers)?,
                        1,
                        dimension(2, config.decoder_hidden_size)?,
                    ],
                };
                (
                    decoder,
                    outputs(&["outputs", "encoded_lengths"])?,
                    outputs(&["outputs", "output_states_1", "output_states_2"])?,
                    kind,
                )
            }
            ModelArch::CohereAed => {
                let decoder = session(&dir.join("decoder-model.int8.onnx"), inference_threads)?;
                let shape = input_shape(&decoder, "decoder_mems")?;
                let dimension = |index: usize| {
                    shape
                        .get(index)
                        .and_then(|&d| usize::try_from(d).ok())
                        .context("unknown decoder cache size")
                };
                let kind = Kind::Aed {
                    prompt: COHERE_PROMPT
                        .iter()
                        .map(|token| Ok(vocab.required(token)? as i64))
                        .collect::<Result<_>>()?,
                    end: vocab.required("<|endoftext|>")?,
                    max_sequence_length: config.max_sequence_length.unwrap_or(512),
                    cache_shape: [dimension(0)?, 1, 0, dimension(3)?],
                };
                (
                    decoder,
                    // Leaves out the word-alignment outputs, which cost time and aren't used.
                    outputs(&["encoder_embeddings", "encoder_mask"])?,
                    outputs(&["logits", "decoder_hidden_states"])?,
                    kind,
                )
            }
        };
        Ok(Self {
            preprocessor,
            encoder,
            encoder_outputs,
            decoder,
            decoder_outputs,
            vocab,
            kind,
        })
    }

    pub(super) fn transcribe(&mut self, samples: &[i16]) -> Result<String> {
        let mut chunks = split(samples);
        // A long pause can fill a whole piece, and the models make up words for silence.
        if chunks.len() > 1 {
            let has_speech = |chunk: &&[i16]| crate::audio_utils::has_speech(chunk, SAMPLE_RATE);
            if chunks.iter().any(has_speech) {
                chunks.retain(has_speech);
            }
        }
        let mut transcripts = Vec::with_capacity(chunks.len());
        for chunk in chunks {
            let text = self.transcribe_chunk(chunk)?;
            if !text.is_empty() {
                transcripts.push(text);
            }
        }
        Ok(transcripts.join(" "))
    }

    fn transcribe_chunk(&mut self, samples: &[i16]) -> Result<String> {
        let samples = match self.kind {
            // Trim dead leading/trailing silence before AED mel/CMVN so short push-to-talk
            // clips aren't dominated by pre-speech silence.
            Kind::Aed { .. } => crate::audio_utils::trim_silence(samples, SAMPLE_RATE, 80, 120),
            Kind::Tdt { .. } => samples,
        };
        let mut waveform: Vec<f32> = samples.iter().map(|&s| f32::from(s) / 32768.0).collect();
        waveform.resize(waveform.len().max(MIN_SAMPLES), 0.0);
        let length = waveform.len();
        let mut features = self.preprocessor.run(ort::inputs! {
            "waveforms" => Tensor::from_array(([1, length], waveform))?,
            "waveforms_lens" => Tensor::from_array(([1], vec![length as i64]))?
        })?;
        let signal = take(&mut features, "features")?;
        let signal_length = take(&mut features, "features_lens")?;
        let encoded = self.encoder.run_with_options(
            ort::inputs! { "audio_signal" => signal, "length" => signal_length },
            &self.encoder_outputs,
        )?;
        match &self.kind {
            Kind::Tdt { blank, state_shape } => decode_tdt(
                encoded,
                &mut self.decoder,
                &self.decoder_outputs,
                &self.vocab,
                *blank,
                *state_shape,
            ),
            Kind::Aed {
                prompt,
                end,
                max_sequence_length,
                cache_shape,
            } => decode_aed(
                encoded,
                &mut self.decoder,
                &self.decoder_outputs,
                &self.vocab,
                prompt,
                *end,
                *max_sequence_length,
                *cache_shape,
            ),
        }
    }
}

fn decode_tdt(
    encoded: SessionOutputs<'_>,
    decoder: &mut Session,
    decoder_outputs: &RunOptions<HasSelectedOutputs>,
    vocab: &Vocab,
    blank: usize,
    state_shape: [usize; 3],
) -> Result<String> {
    let (shape, frames) = encoded["outputs"].try_extract_tensor::<f32>()?;
    ensure!(
        shape.len() == 3 && shape[0] == 1,
        "unexpected encoder output"
    );
    let (hidden, frame_count) = (shape[1] as usize, shape[2] as usize);
    let (_, lengths) = encoded["encoded_lengths"].try_extract_tensor::<i64>()?;
    // INT8 encoders can overestimate the length.
    let length = lengths
        .first()
        .map_or(0, |&length| length.max(0) as usize)
        .min(frame_count);

    let new_state = || -> Result<DynValue> {
        let zeros = vec![0f32; state_shape.iter().product()];
        Ok(Tensor::from_array((state_shape, zeros))?.into_dyn())
    };
    let (mut state_1, mut state_2) = (new_state()?, new_state()?);
    let mut last_token = blank;
    let mut tokens = Vec::new();
    let mut position = 0;
    let mut emitted = 0;
    while position < length {
        let frame: Vec<f32> = (0..hidden)
            .map(|h| frames[h * frame_count + position])
            .collect();
        let mut outputs = decoder.run_with_options(
            ort::inputs! {
                "encoder_outputs" => Tensor::from_array(([1, hidden, 1], frame))?,
                "targets" => Tensor::from_array(([1, 1], vec![last_token as i32]))?,
                "target_length" => Tensor::from_array(([1], vec![1i32]))?,
                "input_states_1" => &state_1,
                "input_states_2" => &state_2
            },
            decoder_outputs,
        )?;
        let (token, step) = {
            let (_, logits) = outputs["outputs"].try_extract_tensor::<f32>()?;
            ensure!(logits.len() > vocab.len(), "unexpected decoder output");
            let (tokens, durations) = logits.split_at(vocab.len());
            // Durations are 0, 1, 2, 3 and 4 frames, so the index is the duration.
            (argmax(tokens), argmax(durations))
        };
        if token != blank {
            tokens.push(token);
            last_token = token;
            emitted += 1;
            state_1 = take(&mut outputs, "output_states_1")?;
            state_2 = take(&mut outputs, "output_states_2")?;
        }
        if step > 0 || token == blank || emitted >= MAX_TOKENS_PER_FRAME {
            position += step.max(1);
            emitted = 0;
        }
    }
    Ok(join_nemo_pieces(tokens.iter().map(|&t| vocab.piece(t))))
}

#[allow(clippy::too_many_arguments)]
fn decode_aed(
    mut encoded: SessionOutputs<'_>,
    decoder: &mut Session,
    decoder_outputs: &RunOptions<HasSelectedOutputs>,
    vocab: &Vocab,
    prompt: &[i64],
    end: usize,
    max_sequence_length: usize,
    cache_shape: [usize; 4],
) -> Result<String> {
    let embeddings = take(&mut encoded, "encoder_embeddings")?;
    let mask = take(&mut encoded, "encoder_mask")?;
    // `from_array` rejects the empty history dimension; allocating the tensor allows it.
    let mut cache = Tensor::<f32>::new(&Allocator::default(), cache_shape)?.into_dyn();
    let mut input = prompt.to_vec();
    let mut bytes = Vec::new();
    for _ in 0..max_sequence_length.saturating_sub(prompt.len()) {
        let mut outputs = decoder.run_with_options(
            ort::inputs! {
                "input_ids" => Tensor::from_array(([1, input.len()], input))?,
                "encoder_embeddings" => &embeddings,
                "encoder_mask" => &mask,
                "decoder_mems" => &cache
            },
            decoder_outputs,
        )?;
        let token = {
            // [1, positions, vocab]; only the last position predicts the next token.
            let (shape, logits) = outputs["logits"].try_extract_tensor::<f32>()?;
            let width = shape.last().map_or(0, |&width| width as usize);
            ensure!(
                width > 0 && logits.len() >= width,
                "unexpected decoder output"
            );
            argmax(&logits[logits.len() - width..])
        };
        if token == end {
            break;
        }
        push_cohere_piece(&mut bytes, vocab.piece(token));
        cache = take(&mut outputs, "decoder_hidden_states")?;
        input = vec![token as i64];
    }
    Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
}

fn session(path: &Path, threads: usize) -> Result<Session> {
    let build = || -> ort::Result<Session> {
        Session::builder()?
            .with_intra_threads(threads)
            .map_err(ort::Error::<()>::from)?
            // Without this, int8 math overflows on x86-64 CPUs that lack VNNI and the transcript
            // turns to garbage. CPUs with VNNI ignore the setting.
            .with_precise_qmm()
            .map_err(ort::Error::<()>::from)?
            .commit_from_file(path)
    };
    build().with_context(|| format!("loading {}", path.display()))
}

fn outputs(names: &[&str]) -> Result<RunOptions<HasSelectedOutputs>> {
    let selector = names
        .iter()
        .fold(OutputSelector::no_default(), |all, &name| all.with(name));
    Ok(RunOptions::new()?.with_outputs(selector))
}

fn take(outputs: &mut SessionOutputs<'_>, name: &str) -> Result<DynValue> {
    outputs
        .remove(name)
        .with_context(|| format!("missing {name} output"))
}

/// Shape of a 32-bit float input, with -1 for dimensions that vary.
fn input_shape(session: &Session, name: &str) -> Result<Vec<i64>> {
    let dtype = session
        .inputs()
        .iter()
        .find(|input| input.name() == name)
        .with_context(|| format!("missing {name} input"))?
        .dtype();
    ensure!(
        dtype.tensor_type() == Some(TensorElementType::Float32),
        "{name} is not a float input"
    );
    Ok(dtype.tensor_shape().context("not a tensor")?.to_vec())
}

fn argmax(values: &[f32]) -> usize {
    let mut best = 0;
    for (i, value) in values.iter().enumerate() {
        if *value > values[best] {
            best = i;
        }
    }
    best
}

/// `vocab.txt`: one `<token> <id>` per line.
struct Vocab(Vec<String>);

impl Vocab {
    fn parse(text: &str) -> Result<Self> {
        let mut pieces = Vec::new();
        for line in text.split('\n').filter(|line| !line.is_empty()) {
            let (piece, id) = line.rsplit_once(' ').context("malformed vocab.txt")?;
            let id: usize = id.trim_end().parse().context("malformed vocab.txt")?;
            ensure!(id == pieces.len(), "vocab.txt is out of order at {id}");
            pieces.push(piece.to_owned());
        }
        ensure!(!pieces.is_empty(), "empty vocab.txt");
        Ok(Self(pieces))
    }

    fn len(&self) -> usize {
        self.0.len()
    }

    fn piece(&self, id: usize) -> &str {
        self.0.get(id).map_or("", String::as_str)
    }

    fn id(&self, piece: &str) -> Option<usize> {
        self.0.iter().position(|p| p == piece)
    }

    fn required(&self, piece: &str) -> Result<usize> {
        self.id(piece)
            .with_context(|| format!("missing {piece} in vocab.txt"))
    }
}

/// Joins sentence pieces ("▁" starts a word), leaving out control tokens and any space the model
/// put before closing punctuation.
fn join_nemo_pieces<'a>(pieces: impl Iterator<Item = &'a str>) -> String {
    let joined: String = pieces
        .filter(|piece| !(piece.starts_with('<') && piece.ends_with('>')))
        .map(|piece| piece.replace('\u{2581}', " "))
        .collect();
    let mut text = String::with_capacity(joined.len());
    let mut chars = joined.trim().chars().peekable();
    while let Some(c) = chars.next() {
        // Only where the punctuation ends a word, so ".env" and "¿Qué" keep their space.
        if matches!(c, '.' | ',' | '?' | '!' | ':' | ';' | '%')
            && chars.peek().is_none_or(|next| next.is_whitespace())
        {
            text.truncate(text.trim_end().len());
        }
        text.push(c);
    }
    text
}

/// Appends a Cohere token. Characters outside the vocabulary are spelled as `<0xHH>` bytes, so
/// text is only valid UTF-8 once all tokens are in.
fn push_cohere_piece(bytes: &mut Vec<u8>, piece: &str) {
    let byte = piece
        .strip_prefix("<0x")
        .and_then(|rest| rest.strip_suffix('>'))
        .and_then(|hex| u8::from_str_radix(hex, 16).ok());
    if let Some(byte) = byte {
        bytes.push(byte);
    } else if !piece.starts_with("<|") && piece != "<unk>" && piece != "<pad>" {
        bytes.extend_from_slice(piece.replace('\u{2581}', " ").as_bytes());
    }
}

/// Cuts long audio into pieces the models can handle, each ending at a quiet moment so words stay
/// whole.
fn split(mut samples: &[i16]) -> Vec<&[i16]> {
    let mut chunks = Vec::new();
    while samples.len() > MAX_SAMPLES {
        let (chunk, rest) = samples.split_at(quietest_cut(&samples[..CHUNK_SAMPLES]));
        chunks.push(chunk);
        samples = rest;
    }
    chunks.push(samples);
    chunks
}

/// Middle of the quietest 200 ms near the end of `samples`, preferring the latest.
fn quietest_cut(samples: &[i16]) -> usize {
    const WINDOW: usize = SAMPLE_RATE / 5;
    const HOP: usize = SAMPLE_RATE / 50;
    let mut quietest = u64::MAX;
    let mut cut = samples.len();
    let first = samples.len().saturating_sub(CUT_SEARCH_SAMPLES);
    for start in (first..=samples.len().saturating_sub(WINDOW)).step_by(HOP) {
        let energy = samples[start..start + WINDOW]
            .iter()
            .map(|&s| u64::from(s.unsigned_abs()).pow(2))
            .sum();
        if energy <= quietest {
            quietest = energy;
            cut = start + WINDOW / 2;
        }
    }
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vocab_lines_are_token_and_id() {
        let vocab = Vocab::parse("<unk> 0\n\u{2581}the 1\n<blk> 2\n").unwrap();
        assert_eq!(vocab.len(), 3);
        assert_eq!(vocab.piece(1), "\u{2581}the");
        assert_eq!(vocab.piece(99), "");
        assert_eq!(vocab.id("<blk>"), Some(2));
        assert!(vocab.required("<|pnc|>").is_err());
        assert!(Vocab::parse("").is_err());
        assert!(Vocab::parse("a 0\nb 2\n").is_err());
        assert!(Vocab::parse("<html>\n").is_err());
    }

    #[test]
    fn nemo_pieces_become_text() {
        let join = |pieces: &[&str]| join_nemo_pieces(pieces.iter().copied());
        assert_eq!(join(&["▁He", "llo", ",", "▁world", "."]), "Hello, world.");
        assert_eq!(
            join(&["▁Hello", "▁", ",", "▁world", "▁", "?"]),
            "Hello, world?"
        );
        assert_eq!(join(&["▁50", "▁", "%", "▁off"]), "50% off");
        assert_eq!(join(&["▁open", "▁", ".", "env"]), "open .env");
        assert_eq!(join(&["▁Hola", ".", "▁", "¿", "Qué"]), "Hola. ¿Qué");
        assert_eq!(join(&["<unk>", "▁Yes", "<|endoftext|>"]), "Yes");
        assert_eq!(join(&[]), "");
    }

    #[test]
    fn cohere_pieces_become_text() {
        let join = |pieces: &[&str]| {
            let mut bytes = Vec::new();
            pieces.iter().for_each(|p| push_cohere_piece(&mut bytes, p));
            String::from_utf8(bytes).unwrap()
        };
        assert_eq!(
            join(&["<|pnc|>", "▁Caf", "é", "<unk>", "<pad>", "."]),
            " Café."
        );
        assert_eq!(
            join(&["▁ok", "▁", "<0xF0>", "<0x9F>", "<0x91>", "<0x8D>"]),
            " ok 👍"
        );
        assert_eq!(join(&["▁a", "<", "b"]), " a<b");
    }

    #[test]
    fn argmax_takes_the_first_maximum() {
        assert_eq!(argmax(&[0.0, 3.0, -1.0, 3.0]), 1);
        assert_eq!(argmax(&[-5.0, -2.0]), 1);
    }

    #[test]
    fn long_audio_is_cut_at_quiet_moments() {
        let second = SAMPLE_RATE;
        assert_eq!(split(&vec![1000; 30 * second]).len(), 1);

        // Loud, with half a second of quiet at 24 s and 50 s.
        let mut samples = vec![1000i16; 70 * second];
        for pause in [24 * second, 50 * second] {
            samples[pause..pause + second / 2].fill(3);
        }
        let chunks = split(&samples);
        let lengths: Vec<usize> = chunks.iter().map(|chunk| chunk.len()).collect();
        assert_eq!(lengths.iter().sum::<usize>(), samples.len(), "nothing lost");
        assert_eq!(chunks.len(), 3);
        assert!((24 * second..24 * second + second / 2).contains(&lengths[0]));
        let second_cut = lengths[0] + lengths[1];
        assert!((50 * second..50 * second + second / 2).contains(&second_cut));

        // Without a quiet moment the pieces are still bounded.
        for chunk in split(&vec![1000; 200 * second]) {
            assert!(chunk.len() <= MAX_SAMPLES && chunk.len() >= 2 * second);
        }
    }
}
