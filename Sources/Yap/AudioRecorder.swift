import AudioToolbox
import AVFoundation
import CoreAudio
import YapCore
import Foundation

/// Records 16 kHz mono signed 16-bit PCM from a microphone, passing it on as it arrives and keeping
/// track of its loudness for the HUD bars.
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
    /// regrow and copy the buffer.
    private static let reservedSamples = 16_000 * 60
    /// 20 ms: how much audio each loudness reading covers.
    private static let meterSamples = 320
    /// 100 ms: what is passed on at a time. The last piece can be shorter.
    private static let chunkSamples = 1_600
    /// A working microphone that is read directly delivers within a few hundredths of a second.
    private static let firstAudioTimeout: DispatchTimeInterval = .milliseconds(400)

    static let hardwareQueue: OperationQueue = {
        let queue = OperationQueue()
        queue.name = "Yap microphone"
        queue.qualityOfService = .userInitiated
        queue.maxConcurrentOperationCount = 1
        return queue
    }()

    private enum Source {
        case device(DeviceInput)
        case engine(AVAudioEngine)
        /// `YAP_TEST_AUDIO_WAV` in place of the microphone; left once the whole file is fed.
        case injected(DispatchGroup)
    }

    private let onChunk: (@Sendable (Data) -> Void)?

    /// Guards everything below. Real-time threads never take it.
    private let lock = NSLock()
    /// Opened and replaced on `hardwareQueue`, except for injected audio.
    private var source: Source?
    private var samples: [Int16] = []
    private var passedOn = 0
    private var metered = 0
    private var loudness: Float = 0
    private var isStopped = false

    private init(onChunk: (@Sendable (Data) -> Void)?) {
        self.onChunk = onChunk
    }

    static var isAuthorized: Bool {
        AVCaptureDevice.authorizationStatus(for: .audio) == .authorized
    }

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

    /// Loudness of the latest audio, from 0 to 1.
    var level: Float {
        lock.lock()
        defer { lock.unlock() }
        return loudness
    }

    /// - Parameter device: a specific microphone, or `nil` for the system's. Naming one avoids opening
    ///   the output device too, which would switch Bluetooth headphones from stereo to their call profile.
    static func start(
        device: AudioInputDevice? = nil,
        cancelled: () -> Bool,
        onChunk: (@Sendable (Data) -> Void)?
    ) throws -> AudioRecorder {
        if TestFaults.trips(.micStall) {
            while !cancelled() { usleep(5_000) }
            throw CancellationError()
        }
        let recorder = AudioRecorder(onChunk: onChunk)
        if let wav = TestAudio.wavPath {
            recorder.startInjected(try TestAudio.loadWAV(at: wav))
            return recorder
        }
        recorder.samples.reserveCapacity(reservedSamples)
        guard !cancelled() else { throw CancellationError() }

        if let device, device.transport.opensPredictably {
            do {
                try recorder.startDevice(device.deviceID)
                return recorder
            } catch {
                fputs("yap: couldn't read \(device.name) directly (\(error)), using AVAudioEngine\n", stderr)
                guard !cancelled() else { throw CancellationError() }
            }
        }
        try recorder.startEngine(deviceID: device?.deviceID, cancelled: cancelled)
        return recorder
    }

    private func startDevice(_ deviceID: AudioDeviceID) throws {
        let input = try DeviceInput(device: deviceID) { [weak self] in self?.append($0) }
        try input.start()
        use(.device(input))
        // A device can open and then stay silent. Rather than record nothing, open it the other way.
        DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + Self.firstAudioTimeout) { [weak self] in
            Self.hardwareQueue.addOperation { [weak self] in
                guard let self, !self.hasStopped, !input.hasDelivered else { return }
                fputs("yap: the microphone opened but delivered nothing, using AVAudioEngine\n", stderr)
                input.close()
                try? self.startEngine(deviceID: deviceID, cancelled: { false })
            }
        }
    }

    private var hasStopped: Bool {
        lock.lock()
        defer { lock.unlock() }
        return isStopped
    }

    private func use(_ next: Source?) {
        lock.lock()
        defer { lock.unlock() }
        source = next
    }

    private var current: Source? {
        lock.lock()
        defer { lock.unlock() }
        return source
    }

    private func startEngine(deviceID: AudioDeviceID?, cancelled: () -> Bool) throws {
        let engine = AVAudioEngine()
        let inputNode = engine.inputNode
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

        // The smallest that macOS supports for a tap.
        let bufferFrames = AVAudioFrameCount(inputFormat.sampleRate * 0.1)
        let ratio = targetFormat.sampleRate / inputFormat.sampleRate
        var scratchBuffer = AVAudioPCMBuffer(
            pcmFormat: targetFormat,
            frameCapacity: AVAudioFrameCount(ceil(Double(bufferFrames) * ratio)) + 128
        )

        inputNode.installTap(onBus: 0, bufferSize: bufferFrames, format: inputFormat) { [weak self] buffer, _ in
            guard let self else { return }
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
            self.append(UnsafeBufferPointer(start: channelData[0], count: Int(outBuffer.frameLength)))
        }

        engine.prepare()
        guard !cancelled() else { throw CancellationError() }
        try engine.start()
        use(.engine(engine))
    }

    /// Feeds `audio` through the same buffer and callbacks as the microphone, without opening audio
    /// hardware. Runs faster than real time; `stop()` waits so every run records every sample.
    private func startInjected(_ audio: [Int16]) {
        let feed = DispatchGroup()
        use(.injected(feed))
        let end = TestFaults.trips(.micDisconnect) ? audio.count / 2 : audio.count
        DispatchQueue.global(qos: .userInitiated).async(group: feed) { [self] in
            audio.withUnsafeBufferPointer { all in
                let frame = 160 // 10 ms, like a microphone
                for start in stride(from: 0, to: end, by: frame) {
                    append(UnsafeBufferPointer(rebasing: all[start..<min(start + frame, end)]))
                }
            }
        }
    }

    /// One caller at a time, in order.
    private func append(_ new: UnsafeBufferPointer<Int16>) {
        lock.lock()
        defer { lock.unlock() }
        guard !isStopped else { return }
        samples.append(contentsOf: new)
        if samples.count - metered >= Self.meterSamples {
            loudness = samples.withUnsafeBufferPointer { AudioUtils.level(samples: UnsafeBufferPointer(rebasing: $0[metered...])) }
            metered = samples.count
        }
        if samples.count - passedOn >= Self.chunkSamples { passOnRest() }
    }

    /// From the recording itself, under its lock, so what is uploaded can't differ from what is kept.
    private func passOnRest() {
        guard let onChunk, passedOn < samples.count else { return }
        samples.withUnsafeBufferPointer { onChunk(AudioUtils.toLittleEndianBytes(UnsafeBufferPointer(rebasing: $0[passedOn...]))) }
        passedOn = samples.count
    }

    func stop() throws -> [Int16] {
        switch current {
        case .injected(let feed): feed.wait()
        case .device(let input): input.finish()
        case .engine, nil: break
        }
        lock.lock()
        isStopped = true
        passOnRest()
        let collected = samples
        samples = []
        lock.unlock()

        // Close the microphone before the next one opens, without waiting on hardware from AppKit.
        Self.hardwareQueue.addOperation { [self] in
            switch current {
            case .device(let input):
                input.close()
            case .engine(let engine):
                engine.inputNode.removeTap(onBus: 0)
                engine.stop()
            case .injected, nil:
                break
            }
            use(nil)
        }

        guard collected.count >= Self.minSamples else {
            throw RecorderError.recordingEmpty
        }
        return collected
    }
}

extension AudioInputDevice.Transport {
    /// Bluetooth microphones take a second or two to open and change their format on the way, and other
    /// kinds, such as an iPhone, can too. `AVAudioEngine` deals with that.
    var opensPredictably: Bool {
        switch self {
        case .builtIn, .usb, .virtual: return true
        case .bluetooth, .other: return false
        }
    }
}
