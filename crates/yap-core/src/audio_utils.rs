/// Input levels mapped onto the HUD meter: at or below floor bars sit flat, at ceiling full height.
pub const FLOOR_DB: f32 = -60.0;
pub const CEIL_DB: f32 = -20.0;

/// `1 / 32768^2`: scales squared `i16` samples to squared full-scale amplitude.
const POWER_SCALE: f64 = 1.0 / (32768.0 * 32768.0);

/// Squares fit in `i32` and sum exactly in `u64`, so this vectorizes without rounding error.
#[inline]
fn square(s: i16) -> u64 {
    let v = i32::from(s);
    (v * v) as u64
}

fn level_from_energy(energy: u64, count: usize) -> f32 {
    if energy == 0 || count == 0 {
        return 0.0;
    }
    let power = energy as f64 * POWER_SCALE / count as f64;
    let db = (10.0 * power.log10()) as f32;
    ((db - FLOOR_DB) / (CEIL_DB - FLOOR_DB)).clamp(0.0, 1.0)
}

/// RMS loudness of signed 16-bit mono PCM samples mapped onto `0.0..=1.0`.
pub fn level(samples: &[i16]) -> f32 {
    level_from_energy(samples.iter().map(|&s| square(s)).sum(), samples.len())
}

/// Same meter value as [`level`], read straight from raw s16le bytes without allocating.
/// A trailing odd byte is ignored.
pub fn level_le_bytes(pcm_le: &[u8]) -> f32 {
    let energy = pcm_le
        .chunks_exact(2)
        .map(|b| square(i16::from_le_bytes([b[0], b[1]])))
        .sum();
    level_from_energy(energy, pcm_le.len() / 2)
}

/// Converts raw s16le bytes to samples. A trailing odd byte is ignored.
pub fn pcm_le_bytes_to_i16(pcm_le: &[u8]) -> Vec<i16> {
    #[cfg(target_endian = "little")]
    {
        let count = pcm_le.len() / 2;
        let mut out = Vec::<i16>::with_capacity(count);
        // SAFETY: `out` owns room for `count` i16s and `pcm_le` holds at least `count * 2`
        // bytes. The copy is bytewise (no source alignment needed), the buffers can't overlap,
        // and every bit pattern is a valid i16 already in native order.
        unsafe {
            std::ptr::copy_nonoverlapping(
                pcm_le.as_ptr(),
                out.as_mut_ptr().cast::<u8>(),
                count * 2,
            );
            out.set_len(count);
        }
        out
    }
    #[cfg(not(target_endian = "little"))]
    {
        pcm_le
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect()
    }
}

/// Encodes 16-bit mono little-endian PCM samples into a standard RIFF WAV container.
pub fn encode_wav(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36u32.wrapping_add(data_len)).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // bytes per second
    out.extend_from_slice(&2u16.to_le_bytes()); // bytes per frame
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    append_little_endian_i16(&mut out, samples);
    out
}

/// Converts signed 16-bit PCM samples to raw little-endian bytes.
pub fn to_little_endian_bytes(samples: &[i16]) -> Vec<u8> {
    let mut data = Vec::with_capacity(samples.len() * 2);
    append_little_endian_i16(&mut data, samples);
    data
}

#[inline]
fn append_little_endian_i16(out: &mut Vec<u8>, samples: &[i16]) {
    #[cfg(target_endian = "little")]
    {
        // SAFETY: i16 has no padding and on little-endian targets its in-memory
        // representation is identical to little-endian byte order.
        let bytes =
            unsafe { std::slice::from_raw_parts(samples.as_ptr().cast::<u8>(), samples.len() * 2) };
        out.extend_from_slice(bytes);
    }
    #[cfg(not(target_endian = "little"))]
    {
        for &s in samples {
            out.extend_from_slice(&s.to_le_bytes());
        }
    }
}

const WAVE_FORMAT_PCM: u16 = 0x0001;
const WAVE_FORMAT_IMA_ADPCM: u16 = 0x0011;
const IMA_BLOCK_ALIGN: usize = 256;
/// One sample in the block header plus two per remaining byte.
const IMA_SAMPLES_PER_BLOCK: usize = (IMA_BLOCK_ALIGN - 4) * 2 + 1;

const IMA_STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

/// `(predictor delta, next step index)` for every step index and 4-bit code.
const IMA_TRANSITIONS: [[(i32, u8); 16]; 89] = {
    const INDEX_SHIFT: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];
    let mut table = [[(0i32, 0u8); 16]; 89];
    let mut index = 0;
    while index < 89 {
        let step = IMA_STEPS[index];
        let mut code = 0;
        while code < 16 {
            let mut delta = step >> 3;
            if code & 4 != 0 {
                delta += step;
            }
            if code & 2 != 0 {
                delta += step >> 1;
            }
            if code & 1 != 0 {
                delta += step >> 2;
            }
            if code & 8 != 0 {
                delta = -delta;
            }
            let next = index as i32 + INDEX_SHIFT[code & 7];
            let next = if next < 0 {
                0
            } else if next > 88 {
                88
            } else {
                next
            };
            table[index][code] = (delta, next as u8);
            code += 1;
        }
        index += 1;
    }
    table
};

struct ImaState {
    predictor: i32,
    index: u8,
}

impl ImaState {
    #[inline]
    fn decode(&mut self, code: u8) -> i16 {
        let (delta, next) = IMA_TRANSITIONS[usize::from(self.index)][usize::from(code & 15)];
        self.predictor = (self.predictor + delta).clamp(-32768, 32767);
        self.index = next;
        self.predictor as i16
    }

    #[inline]
    fn encode(&mut self, sample: i16) -> u8 {
        let step = IMA_STEPS[usize::from(self.index)];
        let diff = i32::from(sample) - self.predictor;
        let mut rest = diff.abs();
        let b2 = i32::from(rest >= step);
        rest -= step * b2;
        let b1 = i32::from(rest >= step >> 1);
        rest -= (step >> 1) * b1;
        let b0 = i32::from(rest >= step >> 2);
        let code = (i32::from(diff < 0) << 3 | b2 << 2 | b1 << 1 | b0) as u8;
        self.decode(code);
        code
    }
}

/// Encodes mono samples as a standard 4-bit IMA-ADPCM RIFF WAV, about 4x smaller than PCM.
///
/// The final block is padded to full size by holding the last sample. The `fact` chunk keeps the
/// exact sample count. Decoders that ignore `fact` (libsndfile) play up to 504 extra samples of
/// padding, which is 32 ms at 16 kHz.
pub fn encode_ima_adpcm_wav(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let data_len = samples.len().div_ceil(IMA_SAMPLES_PER_BLOCK) * IMA_BLOCK_ALIGN;
    let bytes_per_second =
        u64::from(sample_rate) * IMA_BLOCK_ALIGN as u64 / IMA_SAMPLES_PER_BLOCK as u64;
    let mut out = Vec::with_capacity(60 + data_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(52u32.wrapping_add(data_len as u32)).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&20u32.to_le_bytes()); // fmt chunk size
    out.extend_from_slice(&WAVE_FORMAT_IMA_ADPCM.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(bytes_per_second as u32).to_le_bytes());
    out.extend_from_slice(&(IMA_BLOCK_ALIGN as u16).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(&2u16.to_le_bytes()); // extra fmt bytes
    out.extend_from_slice(&(IMA_SAMPLES_PER_BLOCK as u16).to_le_bytes());
    out.extend_from_slice(b"fact");
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(&(samples.len() as u32).to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());

    let mut index = 0u8;
    for chunk in samples.chunks(IMA_SAMPLES_PER_BLOCK) {
        let mut state = ImaState {
            predictor: i32::from(chunk[0]),
            index,
        };
        let mut block = [0u8; IMA_BLOCK_ALIGN];
        block[..2].copy_from_slice(&chunk[0].to_le_bytes());
        block[2] = index;
        let mut pairs = chunk[1..].chunks_exact(2);
        let mut bytes = block[4..].iter_mut();
        for (pair, byte) in pairs.by_ref().zip(bytes.by_ref()) {
            let low = state.encode(pair[0]);
            *byte = low | state.encode(pair[1]) << 4;
        }
        // Only the last block can be short.
        let last = chunk[chunk.len() - 1];
        let mut odd = pairs.remainder().first().copied();
        for byte in bytes {
            let low = state.encode(odd.take().unwrap_or(last));
            *byte = low | state.encode(last) << 4;
        }
        out.extend_from_slice(&block);
        index = state.index;
    }
    out
}

struct WavChunks<'a> {
    format: u16,
    channels: u16,
    sample_rate: u32,
    block_align: usize,
    bits: u16,
    fact: Option<usize>,
    data: &'a [u8],
}

/// Reads the chunks needed for decoding. A `data` chunk cut short by a truncated file yields
/// whatever bytes remain.
fn parse_wav(bytes: &[u8]) -> Option<WavChunks<'_>> {
    if bytes.get(..4)? != b"RIFF" || bytes.get(8..12)? != b"WAVE" {
        return None;
    }
    let u16_at = |b: &[u8], i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?));
    let u32_at = |b: &[u8], i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));

    let mut rest = &bytes[12..];
    let mut fmt = None;
    let mut fact = None;
    loop {
        let id = rest.get(..4)?;
        let size = usize::try_from(u32_at(rest, 4)?).ok()?;
        let available = &rest[8..];
        let body = &available[..size.min(available.len())];
        match id {
            b"fmt " => {
                fmt = Some((
                    u16_at(body, 0)?,
                    u16_at(body, 2)?,
                    u32_at(body, 4)?,
                    usize::from(u16_at(body, 12)?),
                    u16_at(body, 14)?,
                ));
            }
            b"fact" => fact = u32_at(body, 0).and_then(|n| usize::try_from(n).ok()),
            b"data" => {
                let (format, channels, sample_rate, block_align, bits) = fmt?;
                return Some(WavChunks {
                    format,
                    channels,
                    sample_rate,
                    block_align,
                    bits,
                    fact,
                    data: body,
                });
            }
            _ => {}
        }
        // Chunks are padded to an even length.
        rest = available.get(size.checked_add(size & 1)?..)?;
    }
}

fn decode_ima_chunks(wav: &WavChunks<'_>) -> Option<Vec<i16>> {
    if wav.format != WAVE_FORMAT_IMA_ADPCM
        || wav.channels != 1
        || wav.bits != 4
        || wav.block_align <= 4
    {
        return None;
    }
    let capacity = wav.data.len().div_ceil(wav.block_align) * ((wav.block_align - 4) * 2 + 1);
    let mut samples = Vec::with_capacity(capacity.min(wav.data.len() * 2));
    for block in wav.data.chunks(wav.block_align) {
        let Some((header, codes)) = block.split_at_checked(4) else {
            break;
        };
        let first = i16::from_le_bytes([header[0], header[1]]);
        let mut state = ImaState {
            predictor: i32::from(first),
            index: header[2].min(88),
        };
        samples.push(first);
        samples.extend(
            codes
                .iter()
                .flat_map(|&byte| [state.decode(byte), state.decode(byte >> 4)]),
        );
    }
    if let Some(count) = wav.fact {
        samples.truncate(count);
    }
    Some(samples)
}

/// Decodes a mono IMA-ADPCM WAV into samples and its sample rate.
pub fn decode_ima_adpcm_wav(bytes: &[u8]) -> Option<(Vec<i16>, u32)> {
    let wav = parse_wav(bytes)?;
    Some((decode_ima_chunks(&wav)?, wav.sample_rate))
}

/// Returns a 16-bit PCM WAV for any history recording: IMA-ADPCM is decoded, and PCM (older
/// recordings) is returned as is. `None` if the bytes are neither.
pub fn decode_wav_to_pcm_wav(bytes: &[u8]) -> Option<Vec<u8>> {
    let wav = parse_wav(bytes)?;
    match wav.format {
        WAVE_FORMAT_PCM => Some(bytes.to_vec()),
        WAVE_FORMAT_IMA_ADPCM => Some(encode_wav(&decode_ima_chunks(&wav)?, wav.sample_rate)),
        _ => None,
    }
}

/// Lightweight local voice-activity check for 16 kHz mono PCM so accidental silent presses
/// don't paste hallucinated text. Checks for sustained frame energy above an adaptive noise floor
/// with human-speech zero-crossing characteristics.
pub fn has_speech(samples: &[i16], sample_rate: usize) -> bool {
    let frame_size = sample_rate / 50; // 20 ms = 320 samples at 16 kHz
    if frame_size == 0 || samples.len() < frame_size * 3 {
        return false;
    }

    let frame_count = samples.len() / frame_size;
    let mut frame_dbs = Vec::with_capacity(frame_count);
    let mut frame_zcrs = Vec::with_capacity(frame_count);

    for frame in samples.chunks_exact(frame_size) {
        let energy: u64 = frame.iter().map(|&s| square(s)).sum();
        let crossings: u32 = frame
            .iter()
            .zip(&frame[1..])
            .map(|(&prev, &s)| u32::from((prev < 0) != (s < 0)))
            .sum();
        let rms = (energy as f64 * POWER_SCALE / frame_size as f64).sqrt();
        let db: f32 = if rms > 1e-7 {
            (20.0 * rms.log10()) as f32
        } else {
            -120.0
        };
        frame_dbs.push(db);
        frame_zcrs.push(crossings as f32 / frame_size as f32);
    }

    // Estimate background noise floor from the quietest 20% of frames.
    let mut ranked_db = frame_dbs.clone();
    let floor_idx = (frame_count / 5).min(frame_count - 1);
    let noise_floor = *ranked_db
        .select_nth_unstable_by(floor_idx, f32::total_cmp)
        .1;

    // Require an absolute minimum speech level (-45 dBFS) and rise above ambient floor (+8 dB,
    // or already loud >= -28 dBFS in case the whole clip is continuous speech).
    let threshold = (-45.0_f32).max((-28.0_f32).min(noise_floor + 8.0));

    // Require at least 4 speech-like frames (80 ms) with reasonable ZCR (<= 0.45 excludes white-noise hiss/clicks).
    let mut speech_frames = 0;
    for i in 0..frame_count {
        if frame_dbs[i] >= threshold && frame_zcrs[i] <= 0.45 {
            speech_frames += 1;
            if speech_frames >= 4 {
                return true;
            }
        }
    }
    false
}

/// Trims leading and trailing dead silence while preserving speech with small margins.
/// Requires 3 consecutive speech-like frames (60 ms) so isolated keyboard clicks do not anchor
/// the start of a clip. Returns the original slice when no sustained speech span is found.
pub fn trim_silence(
    samples: &[i16],
    sample_rate: usize,
    pre_pad_ms: usize,
    post_pad_ms: usize,
) -> &[i16] {
    let frame_size = sample_rate / 50; // 20 ms = 320 samples at 16 kHz
    if frame_size == 0 || samples.len() < frame_size * 6 {
        return samples;
    }

    let frame_count = samples.len() / frame_size;
    let mut frame_dbs = Vec::with_capacity(frame_count);
    let mut frame_zcrs = Vec::with_capacity(frame_count);

    for frame in samples.chunks_exact(frame_size) {
        let energy: u64 = frame.iter().map(|&s| square(s)).sum();
        let crossings: u32 = frame
            .iter()
            .zip(&frame[1..])
            .map(|(&prev, &s)| u32::from((prev < 0) != (s < 0)))
            .sum();
        let rms = (energy as f64 * POWER_SCALE / frame_size as f64).sqrt();
        let db: f32 = if rms > 1e-7 {
            (20.0 * rms.log10()) as f32
        } else {
            -120.0
        };
        frame_dbs.push(db);
        frame_zcrs.push(crossings as f32 / frame_size as f32);
    }

    let mut ranked_db = frame_dbs.clone();
    let floor_idx = (frame_count / 5).min(frame_count - 1);
    let noise_floor = *ranked_db
        .select_nth_unstable_by(floor_idx, f32::total_cmp)
        .1;
    let threshold = (-45.0_f32).max((-28.0_f32).min(noise_floor + 8.0));

    let mut first_speech: Option<usize> = None;
    let mut last_speech: Option<usize> = None;
    let mut consecutive = 0usize;
    for i in 0..frame_count {
        if frame_dbs[i] >= threshold && frame_zcrs[i] <= 0.45 {
            consecutive += 1;
            if consecutive >= 3 {
                if first_speech.is_none() {
                    first_speech = Some(i - 2);
                }
                last_speech = Some(i + 1);
            }
        } else {
            consecutive = 0;
        }
    }

    let (Some(first), Some(last)) = (first_speech, last_speech) else {
        return samples;
    };
    if first >= last {
        return samples;
    }

    let pre_pad = pre_pad_ms.saturating_mul(sample_rate) / 1000;
    let post_pad = post_pad_ms.saturating_mul(sample_rate) / 1000;
    let start = (first * frame_size).saturating_sub(pre_pad);
    let end = (last * frame_size + post_pad).min(samples.len());
    if end.saturating_sub(start) < frame_size * 6 {
        return samples;
    }
    &samples[start..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    #[test]
    fn audio_level_meter_and_local_vad() {
        let silence = vec![0i16; 16_000];
        assert_eq!(level(&silence), 0.0, "silence level 0");
        assert!(!has_speech(&silence, 16_000), "silence has no speech");

        let tone: Vec<i16> = (0..16_000)
            .map(|i| ((2.0 * PI * 440.0 * i as f64 / 16_000.0).sin() * 10_000.0) as i16)
            .collect();
        assert!(level(&tone) > 0.7, "tone level high");
        assert!(has_speech(&tone, 16_000), "tone detected as speech");
    }

    #[test]
    fn empty_and_short_clips() {
        assert_eq!(level(&[]), 0.0);
        assert!(!has_speech(&[], 16_000));
        assert!(!has_speech(&[1000i16; 100], 16_000));
        assert!(!has_speech(&[1000i16; 16_000], 0));
    }

    #[test]
    fn trim_silence_strips_dead_margins_and_ignores_transient_clicks() {
        let sr = 16_000usize;
        let silence = vec![0i16; sr];
        assert_eq!(trim_silence(&silence, sr, 80, 120).len(), silence.len());

        // 500 ms silence with a 10 ms high-ZCR click at 200 ms, 500 ms 440 Hz tone, 500 ms silence.
        let mut clip = vec![0i16; sr / 2];
        for (i, sample) in clip[sr / 5..sr / 5 + 160].iter_mut().enumerate() {
            *sample = if i % 2 == 0 { 12_000 } else { -12_000 };
        }
        clip.extend(
            (0..sr / 2)
                .map(|i| ((2.0 * PI * 440.0 * i as f64 / sr as f64).sin() * 10_000.0) as i16),
        );
        clip.extend(std::iter::repeat_n(0i16, sr / 2));

        let trimmed = trim_silence(&clip, sr, 80, 120);
        assert!(
            trimmed.len() >= (sr * 65 / 100) && trimmed.len() <= (sr * 80 / 100),
            "expected ~700 ms trimmed clip, got {} samples",
            trimmed.len()
        );
        assert!(has_speech(trimmed, sr));
    }

    #[test]
    fn wav_header_and_little_endian_bytes() {
        let samples = [0i16, 1000, -1000, i16::MAX, i16::MIN];
        let wav = encode_wav(&samples, 16_000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()), 36 + 10);
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(u32::from_le_bytes(wav[16..20].try_into().unwrap()), 16);
        assert_eq!(u16::from_le_bytes(wav[20..22].try_into().unwrap()), 1); // PCM
        assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), 1); // Mono
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u32::from_le_bytes(wav[28..32].try_into().unwrap()), 32_000);
        assert_eq!(u16::from_le_bytes(wav[32..34].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(wav[34..36].try_into().unwrap()), 16);
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 10);
        assert_eq!(&wav[44..], &to_little_endian_bytes(&samples)[..]);
    }

    /// Voice-like signal: gliding harmonics under a syllable envelope, plus breath noise.
    fn speech_like(len: usize) -> Vec<i16> {
        let mut noise = 0x1234_5678u32;
        let mut phase = 0.0f64;
        (0..len)
            .map(|i| {
                let t = i as f64 / 16_000.0;
                phase += 2.0 * PI * (130.0 + 25.0 * (2.0 * PI * 1.3 * t).sin()) / 16_000.0;
                let voice: f64 = (1..=12)
                    .map(|h| (phase * f64::from(h)).sin() / f64::from(h))
                    .sum();
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                let breath = f64::from(noise) / f64::from(u32::MAX) - 0.5;
                let envelope = (2.0 * PI * 2.0 * t).sin().max(0.0);
                (envelope * (voice * 6_000.0 + breath * 800.0)) as i16
            })
            .collect()
    }

    fn snr_db(original: &[i16], decoded: &[i16]) -> f64 {
        let (mut signal, mut error) = (0.0, 0.0);
        for (&a, &b) in original.iter().zip(decoded) {
            signal += f64::from(a).powi(2);
            error += (f64::from(a) - f64::from(b)).powi(2);
        }
        10.0 * (signal / error.max(1.0)).log10()
    }

    #[test]
    fn ima_adpcm_header_and_size() {
        let samples = speech_like(16_000 * 5);
        let wav = encode_ima_adpcm_wav(&samples, 16_000);
        let u16_at = |i: usize| u16::from_le_bytes(wav[i..i + 2].try_into().unwrap());
        let u32_at = |i: usize| u32::from_le_bytes(wav[i..i + 4].try_into().unwrap());
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(u32_at(4) as usize, wav.len() - 8);
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(u32_at(16), 20);
        assert_eq!(u16_at(20), 0x0011);
        assert_eq!(u16_at(22), 1);
        assert_eq!(u32_at(24), 16_000);
        assert_eq!(u32_at(28), 16_000 * 256 / 505);
        assert_eq!(u16_at(32), 256);
        assert_eq!(u16_at(34), 4);
        assert_eq!(u16_at(36), 2);
        assert_eq!(u16_at(38), 505);
        assert_eq!(&wav[40..44], b"fact");
        assert_eq!(u32_at(44), 4);
        assert_eq!(u32_at(48) as usize, samples.len());
        assert_eq!(&wav[52..56], b"data");
        assert_eq!(u32_at(56) as usize, wav.len() - 60);
        assert_eq!((wav.len() - 60) % 256, 0);

        let ratio = encode_wav(&samples, 16_000).len() as f64 / wav.len() as f64;
        assert!(ratio > 3.9, "expected about 4x smaller, got {ratio:.2}x");
    }

    #[test]
    fn ima_adpcm_round_trip_quality() {
        let sine: Vec<i16> = (0..16_000)
            .map(|i| ((2.0 * PI * 440.0 * i as f64 / 16_000.0).sin() * 10_000.0) as i16)
            .collect();
        for (name, samples, floor) in [("sine", sine, 30.0), ("speech", speech_like(32_000), 20.0)]
        {
            let (decoded, rate) =
                decode_ima_adpcm_wav(&encode_ima_adpcm_wav(&samples, 16_000)).unwrap();
            assert_eq!(rate, 16_000);
            assert_eq!(decoded.len(), samples.len());
            let snr = snr_db(&samples, &decoded);
            assert!(snr > floor, "{name} SNR {snr:.1} dB");
        }
    }

    #[test]
    fn ima_adpcm_keeps_exact_length_at_block_edges() {
        for len in [0, 1, 2, 3, 504, 505, 506, 507, 1009, 1010, 1011] {
            let samples = vec![1_200i16; len];
            let wav = encode_ima_adpcm_wav(&samples, 16_000);
            assert_eq!(wav.len(), 60 + len.div_ceil(505) * 256, "len {len}");
            let (decoded, _) = decode_ima_adpcm_wav(&wav).unwrap();
            assert_eq!(decoded.len(), len);
            assert!(decoded.iter().all(|s| (s - 1_200).abs() <= 8), "len {len}");
        }
        // Full-scale square wave exercises predictor clamping.
        let square: Vec<i16> = (0..2_000)
            .map(|i| if i / 20 % 2 == 0 { i16::MAX } else { i16::MIN })
            .collect();
        let (decoded, _) = decode_ima_adpcm_wav(&encode_ima_adpcm_wav(&square, 16_000)).unwrap();
        assert_eq!(decoded.len(), square.len());
    }

    #[test]
    fn decode_wav_to_pcm_wav_handles_both_formats_and_rejects_garbage() {
        let samples = speech_like(4_000);
        let pcm = encode_wav(&samples, 44_100);
        assert_eq!(decode_wav_to_pcm_wav(&pcm).unwrap(), pcm);

        let adpcm = encode_ima_adpcm_wav(&samples, 16_000);
        let (decoded, _) = decode_ima_adpcm_wav(&adpcm).unwrap();
        assert_eq!(
            decode_wav_to_pcm_wav(&adpcm).unwrap(),
            encode_wav(&decoded, 16_000)
        );
        assert!(decode_ima_adpcm_wav(&pcm).is_none());

        for len in 0..adpcm.len().min(700) {
            let _ = decode_wav_to_pcm_wav(&adpcm[..len]); // truncated files must not panic
        }
        assert!(decode_wav_to_pcm_wav(b"not a wav").is_none());
        let mut bad_index = adpcm.clone();
        bad_index[62] = 255;
        assert!(decode_wav_to_pcm_wav(&bad_index).is_some());
        let mut unknown = adpcm;
        unknown[20] = 0x55;
        assert!(decode_wav_to_pcm_wav(&unknown).is_none());
    }

    #[test]
    fn byte_helpers_match_sample_helpers() {
        let mut samples = speech_like(3_001);
        samples.extend([i16::MIN, i16::MAX, 0, -1]);
        let mut bytes = to_little_endian_bytes(&samples);
        assert_eq!(level_le_bytes(&bytes).to_bits(), level(&samples).to_bits());
        assert_eq!(pcm_le_bytes_to_i16(&bytes), samples);
        // Unaligned start and odd trailing byte.
        assert_eq!(pcm_le_bytes_to_i16(&bytes[2..]), samples[1..]);
        let mut shifted = vec![0u8];
        shifted.extend_from_slice(&bytes);
        assert_eq!(pcm_le_bytes_to_i16(&shifted[1..]), samples);
        bytes.push(7);
        assert_eq!(level_le_bytes(&bytes).to_bits(), level(&samples).to_bits());
        assert_eq!(pcm_le_bytes_to_i16(&bytes), samples);

        assert_eq!(level_le_bytes(&[]), 0.0);
        assert_eq!(level_le_bytes(&[1]), 0.0);
        assert!(pcm_le_bytes_to_i16(&[1]).is_empty());
    }
}
