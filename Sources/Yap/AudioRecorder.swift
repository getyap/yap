import AudioToolbox
import AVFoundation
import CoreAudio
import YapCore
import Foundation

/// Records 16 kHz mono signed 16-bit PCM from the default input device via AVAudioEngine,
/// streaming chunks as they arrive and reporting live RMS loudness for the HUD bars.
final class AudioRecorder: @unchecked Sendable {
    enum RecorderError: LocalizedError {
        case microphonePermissionDenied
        case invalidInputFormat
        case converterFailed
        case recordingEmpty

        var errorDescription: String? {
            switch self {
            case .microphonePermissionDenied:
                return "Microphone access is required. Grant it in System Settings → Privacy & Security → Microphone."
            case .invalidInputFormat:
                return "Couldn't read audio format from the input device."
            case .converterFailed:
                return "Couldn't create 16 kHz mono audio converter."
            case .recordingEmpty:
                return "Recording was empty."
            }
        }
    }

    private static let minSamples = 512 // ~32 ms at 16 kHz
    /// One minute (1.9 MB of address space, resident only as it fills), so typical dictations never
    /// regrow and copy the buffer inside the audio callback.
    private static let reservedSamples = 16_000 * 60

    static let hardwareQueue: OperationQueue = {
        let queue = OperationQueue()
        queue.name = "Yap microphone"
        queue.qualityOfService = .userInitiated
        queue.maxConcurrentOperationCount = 1
        return queue
    }()

    private lazy var engine = AVAudioEngine()
    private lazy var inputNode = engine.inputNode
    private let lock = NSLock()
    private var samples: [Int16] = []
    private var isStopped = false
    /// Set when `YAP_TEST_AUDIO_WAV` replaces the microphone; left once the whole file is fed.
    private var injectedFeed: DispatchGroup?

    private init() {}

    static func checkPermission() async -> Bool {
        if TestFaults.trips(.permissionDenied) { return false }
        if TestAudio.wavPath != nil { return true }
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized:
            return true
        case .notDetermined:
            return await AVCaptureDevice.requestAccess(for: .audio)
        case .denied, .restricted:
            return false
        @unknown default:
            return false
        }
    }

    static func start(
        deviceID: AudioDeviceID? = nil,
        cancelled: () -> Bool,
        onChunk: (@Sendable (Data) -> Void)?,
        onLevel: @escaping @Sendable (Float) -> Void
    ) throws -> AudioRecorder {
        if TestFaults.trips(.micStall) {
            while !cancelled() { usleep(5_000) }
            throw CancellationError()
        }
        if let wav = TestAudio.wavPath {
            return try startInjected(TestAudio.loadWAV(at: wav), onChunk: onChunk, onLevel: onLevel)
        }

        let recorder = AudioRecorder()
        recorder.samples.reserveCapacity(reservedSamples)
        let inputNode = recorder.inputNode
        guard !cancelled() else { throw CancellationError() }

        // Pin a specific CoreAudio input device if requested (avoids switching Bluetooth headphones to HFP).
        if var devID = deviceID, devID != AudioDeviceID(kAudioObjectUnknown), let audioUnit = inputNode.audioUnit {
            let status = AudioUnitSetProperty(
                audioUnit,
                kAudioOutputUnitProperty_CurrentDevice,
                kAudioUnitScope_Global,
                0,
                &devID,
                UInt32(MemoryLayout<AudioDeviceID>.size)
            )
            if status != noErr {
                fputs("yap: couldn't bind input device \(devID) (OSStatus \(status)), using default\n", stderr)
            }
        }

        // Use the hardware input format (not outputFormat(forBus: 0)): when the system's
        // default output device runs at a different sample rate than the pinned mic (e.g.
        // 44.1 kHz Bluetooth speaker + 48 kHz built-in mic), outputFormat stays at 44.1 kHz
        // after rebinding CurrentDevice and installTap receives zero callbacks.
        let hwFormat = inputNode.inputFormat(forBus: 0)
        let inputFormat = (hwFormat.sampleRate > 0 && hwFormat.channelCount > 0)
            ? hwFormat
            : inputNode.outputFormat(forBus: 0)
        guard inputFormat.sampleRate > 0, inputFormat.channelCount > 0 else {
            throw RecorderError.invalidInputFormat
        }

        guard let targetFormat = AVAudioFormat(
            commonFormat: .pcmFormatInt16,
            sampleRate: 16_000,
            channels: 1,
            interleaved: true
        ) else {
            throw RecorderError.converterFailed
        }

        guard let converter = AVAudioConverter(from: inputFormat, to: targetFormat) else {
            throw RecorderError.converterFailed
        }

        // Request ~20ms buffers at the native input rate for responsive HUD bars.
        let bufferFrames = AVAudioFrameCount(max(256, Int(inputFormat.sampleRate * 0.02)))
        let ratio = targetFormat.sampleRate / inputFormat.sampleRate
        var scratchBuffer = AVAudioPCMBuffer(
            pcmFormat: targetFormat,
            frameCapacity: AVAudioFrameCount(ceil(Double(bufferFrames) * ratio)) + 128
        )

        inputNode.installTap(onBus: 0, bufferSize: bufferFrames, format: inputFormat) { [weak recorder] buffer, _ in
            guard let recorder else { return }
            let needed = AVAudioFrameCount(ceil(Double(buffer.frameLength) * ratio)) + 64
            if scratchBuffer == nil || scratchBuffer!.frameCapacity < needed {
                scratchBuffer = AVAudioPCMBuffer(pcmFormat: targetFormat, frameCapacity: needed)
            }
            guard let outBuffer = scratchBuffer else { return }
            outBuffer.frameLength = 0

            var error: NSError?
            var consumed = false
            let status = converter.convert(to: outBuffer, error: &error) { _, outStatus in
                if consumed {
                    outStatus.pointee = .noDataNow
                    return nil
                }
                consumed = true
                outStatus.pointee = .haveData
                return buffer
            }
            guard status != .error, error == nil, outBuffer.frameLength > 0,
                  let channelData = outBuffer.int16ChannelData
            else { return }

            let count = Int(outBuffer.frameLength)
            let bufPtr = UnsafeBufferPointer(start: channelData[0], count: count)

            recorder.lock.lock()
            let stopped = recorder.isStopped
            if !stopped {
                recorder.samples.append(contentsOf: bufPtr)
            }
            recorder.lock.unlock()

            if !stopped {
                onLevel(AudioUtils.level(samples: bufPtr))
                onChunk?(AudioUtils.toLittleEndianBytes(bufPtr))
            }
        }

        recorder.engine.prepare()
        guard !cancelled() else { throw CancellationError() }
        try recorder.engine.start()
        return recorder
    }

    /// Feeds `source` through the same buffer and callbacks as the microphone tap, without opening
    /// audio hardware. Runs faster than real time; `stop()` waits so every run records every sample.
    private static func startInjected(
        _ source: [Int16],
        onChunk: (@Sendable (Data) -> Void)?,
        onLevel: @escaping @Sendable (Float) -> Void
    ) -> AudioRecorder {
        let recorder = AudioRecorder()
        let feed = DispatchGroup()
        recorder.injectedFeed = feed
        let end = TestFaults.trips(.micDisconnect) ? source.count / 2 : source.count
        DispatchQueue.global(qos: .userInitiated).async(group: feed) {
            let frame = 320 // 20 ms, like the microphone tap
            for start in stride(from: 0, to: end, by: frame) {
                let chunk = Array(source[start..<min(start + frame, end)])
                recorder.lock.lock()
                let stopped = recorder.isStopped
                if !stopped { recorder.samples.append(contentsOf: chunk) }
                recorder.lock.unlock()
                if stopped { return }
                onLevel(AudioUtils.level(samples: chunk))
                onChunk?(AudioUtils.toLittleEndianBytes(chunk))
            }
        }
        return recorder
    }

    func stop() throws -> [Int16] {
        injectedFeed?.wait()
        lock.lock()
        isStopped = true
        let collected = samples
        samples.removeAll(keepingCapacity: false)
        lock.unlock()

        // Close the tap before the next open, without waiting on hardware from AppKit.
        if injectedFeed == nil {
            Self.hardwareQueue.addOperation { [self] in
                inputNode.removeTap(onBus: 0)
                engine.stop()
            }
        }

        guard collected.count >= Self.minSamples else {
            throw RecorderError.recordingEmpty
        }
        return collected
    }
}
