import AVFoundation
import Foundation

/// Subtle in-memory synthesized start/stop dictation chimes (zero bundled audio files).
/// Tones are synthesized lazily on first playback and the player is released after playback ends.
@MainActor
final class SoundEffects: NSObject, AVAudioPlayerDelegate {
    private lazy var startWav: Data = Self.synthesizeTone(f0: 520, f1: 720, duration: 0.068, gain: 0.16)
    private lazy var stopWav: Data = Self.synthesizeTone(f0: 620, f1: 430, duration: 0.064, gain: 0.15)
    private var activePlayer: AVAudioPlayer?

    func playStart() {
        play(data: startWav)
    }

    func playStop() {
        play(data: stopWav)
    }

    private func play(data: Data) {
        do {
            let player = try AVAudioPlayer(data: data)
            player.delegate = self
            player.volume = 1.0
            player.prepareToPlay()
            player.play()
            activePlayer = player
        } catch {
            // Non-fatal; never interrupt dictation for a sound cue.
        }
    }

    nonisolated func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool) {
        let finishedId = ObjectIdentifier(player)
        Task { @MainActor [weak self] in
            if let current = self?.activePlayer, ObjectIdentifier(current) == finishedId {
                self?.activePlayer = nil
            }
        }
    }

    private static func synthesizeTone(f0: Double, f1: Double, duration: Double, gain: Double) -> Data {
        let sampleRate = 44_100
        let count = Int(Double(sampleRate) * duration)
        var pcm = [Int16](repeating: 0, count: count)
        var phase = 0.0
        for i in 0..<count {
            let t = Double(i) / Double(max(1, count - 1))
            // Smooth pitch glide with gentle cubic ease-out.
            let ease = 1.0 - pow(1.0 - t, 2.5)
            let freq = f0 + (f1 - f0) * ease
            phase += 2.0 * Double.pi * freq / Double(sampleRate)

            // Fast 5 ms attack + smooth cosine fade-out so there is never a click.
            let attack = min(1.0, Double(i) / (Double(sampleRate) * 0.005))
            let release = 0.5 * (1.0 + cos(Double.pi * t))
            let env = attack * release

            // Fundamental + light 2nd harmonic for a warm marimba/pop character.
            let sample = (sin(phase) * 0.85 + sin(phase * 2.0) * 0.15) * env * gain
            let clamped = max(-1.0, min(1.0, sample))
            pcm[i] = Int16(clamped * Double(Int16.max))
        }
        return encodeMono16Wav(samples: pcm, sampleRate: UInt32(sampleRate))
    }

    private static func encodeMono16Wav(samples: [Int16], sampleRate: UInt32) -> Data {
        let dataSize = UInt32(samples.count * 2)
        let riffSize = 36 + dataSize
        var out = Data(capacity: 44 + Int(dataSize))
        func appendLE<T: FixedWidthInteger>(_ value: T) {
            var v = value.littleEndian
            withUnsafeBytes(of: &v) { out.append(contentsOf: $0) }
        }
        out.append(contentsOf: "RIFF".utf8)
        appendLE(riffSize)
        out.append(contentsOf: "WAVEfmt ".utf8)
        appendLE(UInt32(16))
        appendLE(UInt16(1))            // PCM
        appendLE(UInt16(1))            // Mono
        appendLE(sampleRate)
        appendLE(sampleRate * 2)       // Byte rate
        appendLE(UInt16(2))            // Block align
        appendLE(UInt16(16))           // Bits per sample
        out.append(contentsOf: "data".utf8)
        appendLE(dataSize)
        for s in samples {
            appendLE(s)
        }
        return out
    }
}
