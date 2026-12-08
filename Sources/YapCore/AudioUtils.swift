import Foundation

public enum AudioUtils {
    /// Input levels mapped onto the HUD meter: at or below floor bars sit flat, at ceiling full height.
    public static let floorDB: Float = -60.0
    public static let ceilDB: Float = -20.0

    /// RMS loudness of signed 16-bit mono PCM samples mapped onto 0.0...1.0 (matching fishpr's recorder.rs).
    public static func level(samples: [Int16]) -> Float {
        guard !samples.isEmpty else { return 0.0 }
        var power: Double = 0.0
        for s in samples {
            let v = Double(s) / 32768.0
            power += v * v
        }
        power /= Double(samples.count)
        guard power > 0 else { return 0.0 }
        let db = Float(10.0 * log10(power))
        return max(0.0, min(1.0, (db - floorDB) / (ceilDB - floorDB)))
    }

    /// Encodes 16-bit mono little-endian PCM samples into a standard RIFF WAV container.
    public static func encodeWAV(samples: [Int16], sampleRate: UInt32 = 16_000) -> Data {
        let dataLen = UInt32(samples.count * 2)
        var out = Data(capacity: 44 + Int(dataLen))
        func appendLE<T: FixedWidthInteger>(_ value: T) {
            var le = value.littleEndian
            withUnsafeBytes(of: &le) { out.append(contentsOf: $0) }
        }
        out.append(contentsOf: "RIFF".utf8)
        appendLE(UInt32(36 + dataLen))
        out.append(contentsOf: "WAVEfmt ".utf8)
        appendLE(UInt32(16))               // fmt chunk size
        appendLE(UInt16(1))                // PCM
        appendLE(UInt16(1))                // mono
        appendLE(sampleRate)
        appendLE(sampleRate * 2)           // bytes per second
        appendLE(UInt16(2))                // bytes per frame
        appendLE(UInt16(16))               // bits per sample
        out.append(contentsOf: "data".utf8)
        appendLE(dataLen)
        for s in samples {
            appendLE(s)
        }
        return out
    }

    /// Converts signed 16-bit PCM samples to raw little-endian bytes.
    public static func toLittleEndianBytes(_ samples: [Int16]) -> Data {
        var data = Data(capacity: samples.count * 2)
        for s in samples {
            var le = s.littleEndian
            withUnsafeBytes(of: &le) { data.append(contentsOf: $0) }
        }
        return data
    }

    /// Lightweight local voice-activity check for 16 kHz mono PCM so accidental silent presses
    /// don't paste hallucinated text. Checks for sustained frame energy above an adaptive noise floor
    /// with human-speech zero-crossing characteristics.
    public static func hasSpeech(samples: [Int16], sampleRate: Int = 16_000) -> Bool {
        let frameSize = sampleRate / 50 // 20 ms = 320 samples
        guard samples.count >= frameSize * 3 else { return false }

        let frameCount = samples.count / frameSize
        var frameDBs = [Float]()
        frameDBs.reserveCapacity(frameCount)
        var frameZCRs = [Float]()
        frameZCRs.reserveCapacity(frameCount)

        for f in 0..<frameCount {
            let base = f * frameSize
            var sumSq: Double = 0
            var crossings = 0
            var prev = samples[base]
            for i in 0..<frameSize {
                let s = samples[base + i]
                let v = Double(s) / 32768.0
                sumSq += v * v
                if (s >= 0 && prev < 0) || (s < 0 && prev >= 0) {
                    crossings += 1
                }
                prev = s
            }
            let rms = sqrt(sumSq / Double(frameSize))
            let db: Float = rms > 1e-7 ? Float(20.0 * log10(rms)) : -120.0
            frameDBs.append(db)
            frameZCRs.append(Float(crossings) / Float(frameSize))
        }

        // Estimate background noise floor from the quietest 20% of frames.
        let sortedDB = frameDBs.sorted()
        let floorIdx = max(0, min(sortedDB.count - 1, sortedDB.count / 5))
        let noiseFloor = sortedDB[floorIdx]

        // Require an absolute minimum speech level (-45 dBFS) and rise above ambient floor (+8 dB,
        // or already loud >= -28 dBFS in case the whole clip is continuous speech).
        let threshold = max(-45.0, min(-28.0, noiseFloor + 8.0))

        // Require at least 4 speech-like frames (80 ms) with reasonable ZCR (< 0.45 excludes white-noise hiss/clicks).
        var speechFrames = 0
        for i in 0..<frameCount {
            if frameDBs[i] >= threshold && frameZCRs[i] <= 0.45 {
                speechFrames += 1
                if speechFrames >= 4 {
                    return true
                }
            }
        }
        return false
    }
}
