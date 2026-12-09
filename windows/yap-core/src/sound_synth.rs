use std::f64::consts::PI;

use crate::audio_utils::encode_wav;

/// Subtle in-memory synthesized rising pop chime for dictation start (~68 ms, 44.1 kHz mono 16-bit WAV).
pub fn start_chime_wav() -> Vec<u8> {
    synthesize_tone(520.0, 720.0, 0.068, 0.16)
}

/// Subtle in-memory synthesized falling pop chime for dictation stop (~64 ms, 44.1 kHz mono 16-bit WAV).
pub fn stop_chime_wav() -> Vec<u8> {
    synthesize_tone(620.0, 430.0, 0.064, 0.15)
}

fn synthesize_tone(f0: f64, f1: f64, duration: f64, gain: f64) -> Vec<u8> {
    const SAMPLE_RATE: u32 = 44_100;
    let count = (f64::from(SAMPLE_RATE) * duration) as usize;
    let mut pcm = Vec::with_capacity(count);
    let denom = count.saturating_sub(1).max(1) as f64;
    let mut phase = 0.0_f64;

    for i in 0..count {
        let t = i as f64 / denom;
        // Smooth pitch glide with gentle ease-out.
        let ease = 1.0 - (1.0 - t).powf(2.5);
        let freq = f0 + (f1 - f0) * ease;
        phase += 2.0 * PI * freq / f64::from(SAMPLE_RATE);

        // Fast 5 ms attack + smooth cosine fade-out so there is never a click.
        let attack = (i as f64 / (f64::from(SAMPLE_RATE) * 0.005)).min(1.0);
        let release = 0.5 * (1.0 + (PI * t).cos());
        let env = attack * release;

        // Fundamental + light 2nd harmonic for a warm marimba/pop character.
        let sample = (phase.sin() * 0.85 + (phase * 2.0).sin() * 0.15) * env * gain;
        let clamped = sample.clamp(-1.0, 1.0);
        pcm.push((clamped * f64::from(i16::MAX)) as i16);
    }

    encode_wav(&pcm, SAMPLE_RATE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_valid_44k_mono_wav(wav: &[u8], expected_samples: usize) {
        let expected_data_bytes = (expected_samples * 2) as u32;
        assert_eq!(wav.len(), 44 + expected_data_bytes as usize);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(
            u32::from_le_bytes(wav[4..8].try_into().unwrap()),
            36 + expected_data_bytes
        );
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(u32::from_le_bytes(wav[16..20].try_into().unwrap()), 16);
        assert_eq!(u16::from_le_bytes(wav[20..22].try_into().unwrap()), 1); // PCM
        assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), 1); // Mono
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 44_100);
        assert_eq!(u32::from_le_bytes(wav[28..32].try_into().unwrap()), 88_200);
        assert_eq!(u16::from_le_bytes(wav[32..34].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(wav[34..36].try_into().unwrap()), 16);
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(
            u32::from_le_bytes(wav[40..44].try_into().unwrap()),
            expected_data_bytes
        );

        // Verify start & end samples are near zero (click-free envelope) and middle has energy.
        let samples: Vec<i16> = wav[44..]
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(samples[0], 0);
        assert_eq!(*samples.last().unwrap(), 0);
        let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        assert!(peak > 1000, "chime should have audible amplitude, got {peak}");
    }

    #[test]
    fn start_and_stop_chime_wavs_are_valid() {
        let start = start_chime_wav();
        let stop = stop_chime_wav();
        assert_valid_44k_mono_wav(&start, (44_100.0 * 0.068) as usize);
        assert_valid_44k_mono_wav(&stop, (44_100.0 * 0.064) as usize);
        assert_ne!(start, stop);
    }
}
