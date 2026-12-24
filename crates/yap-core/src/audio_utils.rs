/// Input levels mapped onto the HUD meter: at or below floor bars sit flat, at ceiling full height.
pub const FLOOR_DB: f32 = -60.0;
pub const CEIL_DB: f32 = -20.0;

/// RMS loudness of signed 16-bit mono PCM samples mapped onto `0.0..=1.0`.
pub fn level(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut power: f64 = 0.0;
    for &s in samples {
        let v = f64::from(s) / 32768.0;
        power += v * v;
    }
    power /= samples.len() as f64;
    if power <= 0.0 {
        return 0.0;
    }
    let db = (10.0 * power.log10()) as f32;
    ((db - FLOOR_DB) / (CEIL_DB - FLOOR_DB)).clamp(0.0, 1.0)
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

    for f in 0..frame_count {
        let base = f * frame_size;
        let mut sum_sq: f64 = 0.0;
        let mut crossings: usize = 0;
        let mut prev = samples[base];
        for i in 0..frame_size {
            let s = samples[base + i];
            let v = f64::from(s) / 32768.0;
            sum_sq += v * v;
            if (s >= 0 && prev < 0) || (s < 0 && prev >= 0) {
                crossings += 1;
            }
            prev = s;
        }
        let rms = (sum_sq / frame_size as f64).sqrt();
        let db: f32 = if rms > 1e-7 {
            (20.0 * rms.log10()) as f32
        } else {
            -120.0
        };
        frame_dbs.push(db);
        frame_zcrs.push(crossings as f32 / frame_size as f32);
    }

    // Estimate background noise floor from the quietest 20% of frames.
    let mut sorted_db = frame_dbs.clone();
    sorted_db.sort_by(f32::total_cmp);
    let floor_idx = (sorted_db.len() / 5).min(sorted_db.len() - 1);
    let noise_floor = sorted_db[floor_idx];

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
}
