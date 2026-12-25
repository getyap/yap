import AVFoundation
import Foundation
import Speech
import YapCore

/// Zero-dependency on-device transcriber powered by Apple's built-in Speech framework.
/// Used when picked in the Models tab, or as the fallback when Yap Cloud is unreachable.
enum OfflineSpeechTranscriber {
    enum FallbackError: LocalizedError {
        case unavailable
        case permissionDenied
        case bufferFailed
        case emptyResult

        var errorDescription: String? {
            switch self {
            case .unavailable: return "On-device Apple Speech recognition is unavailable on this Mac."
            case .permissionDenied: return "Speech Recognition permission was denied."
            case .bufferFailed: return "Couldn't prepare PCM audio buffer for offline transcription."
            case .emptyResult: return "Offline recognizer returned no speech."
            }
        }
    }

    static var isSupportedOnThisMac: Bool {
        guard let rec = SFSpeechRecognizer(locale: Locale(identifier: "en-US")) else { return false }
        return rec.supportsOnDeviceRecognition
    }

    static var isAuthorized: Bool { SFSpeechRecognizer.authorizationStatus() == .authorized }

    static func transcribe(samples: [Int16]) async throws -> String {
        guard !samples.isEmpty else { throw FallbackError.emptyResult }

        let auth = await ensureAuthorization()
        guard auth == .authorized else {
            throw FallbackError.permissionDenied
        }

        let recognizer = SFSpeechRecognizer(locale: Locale.current)
            ?? SFSpeechRecognizer(locale: Locale(identifier: "en-US"))
        guard let recognizer, recognizer.isAvailable, recognizer.supportsOnDeviceRecognition else {
            throw FallbackError.unavailable
        }

        guard let format = AVAudioFormat(
            commonFormat: .pcmFormatFloat32,
            sampleRate: 16_000,
            channels: 1,
            interleaved: false
        ),
        let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(samples.count)),
        let channelData = buffer.floatChannelData?[0]
        else {
            throw FallbackError.bufferFailed
        }

        buffer.frameLength = AVAudioFrameCount(samples.count)
        let scale: Float = 1.0 / 32_768.0
        for i in 0..<samples.count {
            channelData[i] = Float(samples[i]) * scale
        }

        let request = SFSpeechAudioBufferRecognitionRequest()
        request.requiresOnDeviceRecognition = true
        request.shouldReportPartialResults = false
        request.addsPunctuation = true
        request.append(buffer)
        request.endAudio()

        return try await withCheckedThrowingContinuation { cont in
            final class Box: @unchecked Sendable {
                let lock = NSLock()
                var resumed = false
                var task: SFSpeechRecognitionTask?
                var deadline: Deadline?
                let cont: CheckedContinuation<String, Error>
                init(_ cont: CheckedContinuation<String, Error>) { self.cont = cont }
                func finish(_ result: Result<String, Error>) {
                    lock.lock()
                    let shouldResume = !resumed
                    resumed = true
                    let t = task
                    task = nil
                    deadline?.cancel()
                    deadline = nil
                    lock.unlock()
                    if shouldResume {
                        t?.cancel()
                        cont.resume(with: result)
                    }
                }
            }

            let box = Box(cont)

            // Safety timeout (12s) so offline recognition never hangs the HUD.
            box.deadline = Deadline(after: 12) { box.finish(.failure(FallbackError.emptyResult)) }

            let recognitionTask = recognizer.recognitionTask(with: request) { result, error in
                if let error {
                    box.finish(.failure(error))
                    return
                }
                guard let result else { return }
                if result.isFinal {
                    let text = result.bestTranscription.formattedString
                        .trimmingCharacters(in: .whitespacesAndNewlines)
                    if text.isEmpty {
                        box.finish(.failure(FallbackError.emptyResult))
                    } else {
                        box.finish(.success(text))
                    }
                }
            }
            box.lock.lock()
            box.task = recognitionTask
            box.lock.unlock()
        }
    }

    static func ensureAuthorization() async -> SFSpeechRecognizerAuthorizationStatus {
        let current = SFSpeechRecognizer.authorizationStatus()
        // An automated run must never put a permission prompt on screen.
        if current != .notDetermined || TestSeams.controlDir != nil {
            return current
        }
        return await withCheckedContinuation { cont in
            SFSpeechRecognizer.requestAuthorization { status in
                cont.resume(returning: status)
            }
        }
    }
}
