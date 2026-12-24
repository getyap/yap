//! Playback length and export of saved recordings.
//!
//! Free of Win32 calls, so it can be tested on any platform.

#![cfg_attr(not(windows), allow(dead_code))]

use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::time::Duration;

use yap_core::audio_utils::decode_wav_to_pcm_wav;

/// Enough of a file to reach its `data` chunk. Yap's own PCM recordings have a 44-byte header.
const HEADER_LEN: u64 = 4096;

/// Exact length of a PCM WAV. `header` is the start of the file and `file_len` its full size, so a
/// truncated recording counts only the audio it has. `None` if it isn't a PCM WAV.
pub fn pcm_wav_duration(header: &[u8], file_len: u64) -> Option<Duration> {
    const WAVE_FORMAT_PCM: u16 = 1;
    let u16_at = |i: usize| Some(u16::from_le_bytes(header.get(i..i + 2)?.try_into().ok()?));
    let u32_at = |i: usize| Some(u32::from_le_bytes(header.get(i..i + 4)?.try_into().ok()?));
    if header.get(..4)? != b"RIFF" || header.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut at = 12usize;
    let mut format = None;
    loop {
        let size = u32_at(at + 4)?;
        let body = at + 8;
        match header.get(at..at + 4)? {
            b"fmt " => format = Some((u16_at(body)?, u32_at(body + 4)?, u16_at(body + 12)?)),
            b"data" => {
                let (tag, sample_rate, block_align) = format?;
                if tag != WAVE_FORMAT_PCM || sample_rate == 0 || block_align == 0 {
                    return None;
                }
                let bytes = u64::from(size).min(file_len.saturating_sub(body as u64));
                let frames = bytes / u64::from(block_align);
                return Some(Duration::from_secs_f64(
                    frames as f64 / f64::from(sample_rate),
                ));
            }
            _ => {}
        }
        // Chunks are padded to an even length.
        let size = usize::try_from(size).ok()?;
        at = body.checked_add(size)?.checked_add(size & 1)?;
    }
}

/// [`pcm_wav_duration`] of a file, after reading only its header.
pub fn pcm_file_duration(path: &Path) -> Option<Duration> {
    let file = fs::File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    let mut header = Vec::new();
    file.take(HEADER_LEN).read_to_end(&mut header).ok()?;
    pcm_wav_duration(&header, file_len)
}

/// Saves a recording as a PCM WAV, which every media player opens. A file that can't be decoded is
/// copied as is. An existing `dest` is replaced only once the new file is complete.
pub fn export(source: &Path, dest: &Path) -> io::Result<()> {
    let bytes = fs::read(source)?;
    let wav = decode_wav_to_pcm_wav(&bytes).unwrap_or(bytes);
    let name = dest
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a file path"))?;
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(format!(".{}.tmp", std::process::id()));
    let tmp = dest.with_file_name(tmp_name);
    let result = fs::write(&tmp, wav).and_then(|()| fs::rename(&tmp, dest));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use yap_core::audio_utils::{decode_ima_adpcm_wav, encode_ima_adpcm_wav, encode_wav};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("yap-win-{name}-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn tone(len: usize) -> Vec<i16> {
        (0..len).map(|i| ((i % 100) * 80) as i16).collect()
    }

    #[test]
    fn duration_is_exact() {
        let wav = encode_wav(&tone(24_000), 16_000);
        let len = wav.len() as u64;
        let expected = Some(Duration::from_millis(1_500));
        assert_eq!(pcm_wav_duration(&wav, len), expected);
        assert_eq!(pcm_wav_duration(&wav[..44], len), expected, "header only");

        let empty = encode_wav(&[], 16_000);
        assert_eq!(pcm_wav_duration(&empty, 44), Some(Duration::ZERO));

        // Compressed recordings are measured after decoding, without the block padding.
        let decoded = decode_wav_to_pcm_wav(&encode_ima_adpcm_wav(&tone(24_001), 16_000)).unwrap();
        assert_eq!(
            pcm_wav_duration(&decoded, decoded.len() as u64),
            Some(Duration::from_secs_f64(24_001.0 / 16_000.0))
        );
    }

    #[test]
    fn duration_handles_extra_chunks_and_truncated_files() {
        let mut wav = encode_wav(&tone(16_000), 16_000);
        // An odd-sized chunk before the audio, with its padding byte.
        wav.splice(36..36, *b"LIST\x03\x00\x00\x00abc\x00");
        assert_eq!(
            pcm_wav_duration(&wav, wav.len() as u64),
            Some(Duration::from_secs(1))
        );

        let wav = encode_wav(&tone(16_000), 16_000);
        assert_eq!(
            pcm_wav_duration(&wav, 44 + 16_000),
            Some(Duration::from_millis(500))
        );
    }

    #[test]
    fn duration_rejects_anything_else() {
        let adpcm = encode_ima_adpcm_wav(&tone(1_000), 16_000);
        assert_eq!(pcm_wav_duration(&adpcm, adpcm.len() as u64), None);
        for bytes in [&b""[..], b"RIFF", b"RIFF\0\0\0\0WAVE", b"not a wav file at all"] {
            assert_eq!(pcm_wav_duration(bytes, bytes.len() as u64), None);
        }
        // A chunk that claims to be huge must not overflow.
        assert_eq!(pcm_wav_duration(b"RIFF\0\0\0\0WAVEjunk\xff\xff\xff\xff", 20), None);
    }

    #[test]
    fn export_writes_pcm_and_replaces_atomically() {
        let dir = TempDir::new("export");
        let source = dir.0.join("in.wav");
        let dest = dir.0.join("out.wav");
        fs::write(&dest, "previous").unwrap();

        let adpcm = encode_ima_adpcm_wav(&tone(3_000), 16_000);
        fs::write(&source, &adpcm).unwrap();
        export(&source, &dest).unwrap();
        let (samples, rate) = decode_ima_adpcm_wav(&adpcm).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), encode_wav(&samples, rate));

        // Older PCM recordings, and files that can't be decoded, are copied unchanged.
        for bytes in [encode_wav(&tone(500), 16_000), b"unknown".to_vec()] {
            fs::write(&source, &bytes).unwrap();
            export(&source, &dest).unwrap();
            assert_eq!(fs::read(&dest).unwrap(), bytes);
        }
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2, "no temporary files");
        assert_eq!(pcm_file_duration(&source), None);
    }

    #[test]
    fn a_failed_export_keeps_the_existing_file() {
        let dir = TempDir::new("export-fail");
        let dest = dir.0.join("out.wav");
        fs::write(&dest, "previous").unwrap();
        assert!(export(&dir.0.join("missing.wav"), &dest).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"previous");

        // `dest` is a folder, so the final rename fails.
        let source = dir.0.join("in.wav");
        fs::write(&source, encode_wav(&tone(10), 16_000)).unwrap();
        let folder = dir.0.join("folder");
        fs::create_dir(&folder).unwrap();
        assert!(export(&source, &folder).is_err());
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 3, "no temporary files");
    }
}
