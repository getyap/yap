import Foundation

public enum AudioUtils {
    /// Input levels mapped onto the HUD meter: at or below floor bars sit flat, at ceiling full height.
    public static let floorDB: Float = -60.0
    public static let ceilDB: Float = -20.0
    private static let invScaleSq: Double = 1.0 / (32768.0 * 32768.0)

    /// RMS loudness of signed 16-bit mono PCM samples mapped onto 0.0...1.0.
    public static func level(samples: [Int16]) -> Float {
        samples.withUnsafeBufferPointer { level(samples: $0) }
    }

    /// Zero-copy RMS loudness directly over an `UnsafeBufferPointer<Int16>`.
    public static func level(samples: UnsafeBufferPointer<Int16>) -> Float {
        let count = samples.count
        guard count > 0, let base = samples.baseAddress else { return 0.0 }
        let power = (Double(sumOfSquares(base, count)) * invScaleSq) / Double(count)
        guard power > 0 else { return 0.0 }
        let db = Float(10.0 * log10(power))
        return max(0.0, min(1.0, (db - floorDB) / (ceilDB - floorDB)))
    }

    /// Exact, and in integers so that it runs on several samples at once.
    @inline(__always)
    private static func sumOfSquares(_ samples: UnsafePointer<Int16>, _ count: Int) -> Int64 {
        var sum: Int64 = 0
        for i in 0..<count {
            let v = Int32(samples[i])
            sum &+= Int64(v &* v)
        }
        return sum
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
        samples.withUnsafeBufferPointer { appendLittleEndianBytes($0, to: &out) }
        return out
    }

    /// Converts signed 16-bit PCM samples to raw little-endian bytes.
    public static func toLittleEndianBytes(_ samples: [Int16]) -> Data {
        samples.withUnsafeBufferPointer { toLittleEndianBytes($0) }
    }

    /// Zero-copy conversion from an `UnsafeBufferPointer<Int16>` to raw little-endian bytes.
    public static func toLittleEndianBytes(_ samples: UnsafeBufferPointer<Int16>) -> Data {
        guard !samples.isEmpty else { return Data() }
        #if _endian(little)
        return Data(bytes: samples.baseAddress!, count: samples.count * 2)
        #else
        var data = Data(capacity: samples.count * 2)
        appendLittleEndianBytes(samples, to: &data)
        return data
        #endif
    }

    private static func appendLittleEndianBytes(_ samples: UnsafeBufferPointer<Int16>, to out: inout Data) {
        guard !samples.isEmpty, let base = samples.baseAddress else { return }
        #if _endian(little)
        out.append(UnsafeRawPointer(base).assumingMemoryBound(to: UInt8.self), count: samples.count * 2)
        #else
        for i in 0..<samples.count {
            var le = base[i].littleEndian
            withUnsafeBytes(of: &le) { out.append(contentsOf: $0) }
        }
        #endif
    }

    /// Lightweight local voice-activity check for 16 kHz mono PCM so accidental silent presses
    /// don't paste hallucinated text. Checks for sustained frame energy above an adaptive noise floor
    /// with human-speech zero-crossing characteristics.
    public static func hasSpeech(samples: [Int16], sampleRate: Int = 16_000) -> Bool {
        let frameSize = sampleRate / 50 // 20 ms = 320 samples
        guard frameSize > 0, samples.count >= frameSize * 3 else { return false }

        let frameCount = samples.count / frameSize
        var frameDBs = [Float]()
        frameDBs.reserveCapacity(frameCount)
        var frameZCRs = [Float]()
        frameZCRs.reserveCapacity(frameCount)
        let invFrameCount = invScaleSq / Double(frameSize)
        let invFrameSizeF = 1.0 / Float(frameSize)

        samples.withUnsafeBufferPointer { buf in
            guard let basePtr = buf.baseAddress else { return }
            for f in 0..<frameCount {
                let frame = basePtr + f * frameSize
                // Neighbours on either side of zero differ in their sign bit.
                var crossings: Int32 = 0
                for i in 1..<frameSize {
                    crossings &+= Int32(UInt16(bitPattern: frame[i] ^ frame[i - 1]) >> 15)
                }
                let power = Double(sumOfSquares(frame, frameSize)) * invFrameCount
                let db: Float = power > 1e-14 ? Float(10.0 * log10(power)) : -120.0
                frameDBs.append(db)
                frameZCRs.append(Float(crossings) * invFrameSizeF)
            }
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

    /// Trims leading and trailing dead silence while preserving speech with small margins.
    /// Requires 3 consecutive speech-like frames (60 ms) so isolated keyboard clicks do not anchor
    /// the start of a clip. Returns the original slice when no sustained speech span is found.
    public static func trimSilence(
        samples: [Int16],
        sampleRate: Int = 16_000,
        prePadMs: Int = 80,
        postPadMs: Int = 120
    ) -> [Int16] {
        let frameSize = sampleRate / 50 // 20 ms
        guard frameSize > 0, samples.count >= frameSize * 6 else { return samples }

        let frameCount = samples.count / frameSize
        var frameDBs = [Float]()
        frameDBs.reserveCapacity(frameCount)
        var frameZCRs = [Float]()
        frameZCRs.reserveCapacity(frameCount)
        let invFrameCount = invScaleSq / Double(frameSize)
        let invFrameSizeF = 1.0 / Float(frameSize)

        samples.withUnsafeBufferPointer { buf in
            guard let basePtr = buf.baseAddress else { return }
            for f in 0..<frameCount {
                let frame = basePtr + f * frameSize
                var crossings: Int32 = 0
                for i in 1..<frameSize {
                    crossings &+= Int32(UInt16(bitPattern: frame[i] ^ frame[i - 1]) >> 15)
                }
                let power = Double(sumOfSquares(frame, frameSize)) * invFrameCount
                let db: Float = power > 1e-14 ? Float(10.0 * log10(power)) : -120.0
                frameDBs.append(db)
                frameZCRs.append(Float(crossings) * invFrameSizeF)
            }
        }

        let sortedDB = frameDBs.sorted()
        let floorIdx = max(0, min(sortedDB.count - 1, sortedDB.count / 5))
        let noiseFloor = sortedDB[floorIdx]
        let threshold = max(-45.0, min(-28.0, noiseFloor + 8.0))

        var firstSpeechFrame: Int?
        var lastSpeechFrame: Int?
        var consecutive = 0
        for i in 0..<frameCount {
            if frameDBs[i] >= threshold && frameZCRs[i] <= 0.45 {
                consecutive += 1
                if consecutive >= 3 {
                    if firstSpeechFrame == nil {
                        firstSpeechFrame = i - 2
                    }
                    lastSpeechFrame = i + 1
                }
            } else {
                consecutive = 0
            }
        }

        guard let first = firstSpeechFrame, let last = lastSpeechFrame, first < last else {
            return samples
        }

        let prePadSamples = max(0, prePadMs) * sampleRate / 1000
        let postPadSamples = max(0, postPadMs) * sampleRate / 1000
        let start = max(0, first * frameSize - prePadSamples)
        let end = min(samples.count, last * frameSize + postPadSamples)
        guard end - start >= frameSize * 6, (start > 0 || end < samples.count) else {
            return samples
        }
        return Array(samples[start..<end])
    }
}
