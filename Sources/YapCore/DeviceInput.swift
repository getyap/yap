import AVFAudio
import CoreAudio
import Foundation
import os

/// Reads one microphone straight from Core Audio and converts it to 16 kHz mono.
///
/// `AVAudioEngine` hands audio over in pieces of at least 100 ms, whatever size is asked for, so stopping
/// lost everything said since the last piece. A device delivers about every 10 ms, and `finish()` passes
/// on all of it.
///
/// The device's real-time thread only copies into a buffer made beforehand. Conversion and everything
/// after it run on a queue of their own.
public final class DeviceInput: @unchecked Sendable {
    public enum Failure: Error, Equatable {
        /// Not plain 32-bit float audio, which is what Core Audio gives apps for nearly every device.
        case unsupportedFormat
        case coreAudio(OSStatus)
    }

    /// Called in order on this input's queue, and during `finish()`.
    public typealias Handler = @Sendable (UnsafeBufferPointer<Int16>) -> Void

    private let device: AudioDeviceID
    private let ring: SampleRing
    private let queue = DispatchQueue(label: "Yap microphone input", qos: .userInteractive)
    private let arrivals: DispatchSourceUserDataAdd
    private let handler: Handler
    private var resampler: Resampler
    private var isFinished = false
    private var procID: AudioDeviceIOProcID?
    private var rateListener: AudioObjectPropertyListenerBlock?

    private static var nominalRate: AudioObjectPropertyAddress {
        AudioObjectPropertyAddress(
            mSelector: kAudioDevicePropertyNominalSampleRate, mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
    }

    /// Prepares the device without turning it on.
    public init(device: AudioDeviceID, handler: @escaping Handler) throws {
        let format = try Self.inputFormat(of: device)
        self.device = device
        self.handler = handler
        ring = SampleRing(frames: Int(format.mSampleRate)) // One second, a hundred times what is ever waiting.
        resampler = try Resampler(from: format.mSampleRate)
        arrivals = DispatchSource.makeUserDataAddSource(queue: queue)
        arrivals.setEventHandler { [weak self] in self?.passOn() }
        arrivals.activate()
    }

    deinit {
        close()
        arrivals.cancel()
    }

    /// Whether the device has delivered anything since `start()`.
    public var hasDelivered: Bool { ring.hasDelivered }

    public func start() throws {
        try Self.check(AudioDeviceCreateIOProcIDWithBlock(&procID, device, nil) { [ring, arrivals] _, input, _, _, _ in
            let buffer = input.pointee.mBuffers
            guard let data = buffer.mData, buffer.mNumberChannels > 0 else { return }
            let channels = Int(buffer.mNumberChannels)
            ring.write(
                data.assumingMemoryBound(to: Float.self), stride: channels,
                frames: Int(buffer.mDataByteSize) / (MemoryLayout<Float>.size * channels)
            )
            arrivals.add(data: 1)
        })
        leaveOutputsAlone()
        // Another app can change the device's sample rate while it is recording.
        let listener: AudioObjectPropertyListenerBlock = { [weak self] _, _ in self?.sampleRateChanged() }
        var address = Self.nominalRate
        if AudioObjectAddPropertyListenerBlock(device, &address, queue, listener) == noErr { rateListener = listener }
        do {
            try Self.check(AudioDeviceStart(device, procID))
        } catch {
            close()
            throw error
        }
    }

    /// A headset is one device, and by default an app that reads its microphone turns on its speakers too.
    private func leaveOutputsAlone() {
        var address = AudioObjectPropertyAddress(
            mSelector: kAudioDevicePropertyIOProcStreamUsage, mScope: kAudioDevicePropertyScopeOutput,
            mElement: kAudioObjectPropertyElementMain
        )
        var size: UInt32 = 0
        guard let procID, AudioObjectGetPropertyDataSize(device, &address, 0, nil, &size) == noErr,
              Int(size) >= MemoryLayout<AudioHardwareIOProcStreamUsage>.size
        else { return }
        withUnsafeTemporaryAllocation(
            byteCount: Int(size), alignment: MemoryLayout<AudioHardwareIOProcStreamUsage>.alignment
        ) { bytes in
            let usage = bytes.baseAddress!.bindMemory(to: AudioHardwareIOProcStreamUsage.self, capacity: 1)
            usage.pointee.mIOProc = unsafeBitCast(procID, to: UnsafeMutableRawPointer.self)
            guard AudioObjectGetPropertyData(device, &address, 0, nil, &size, usage) == noErr else { return }
            // The last member is the first of `mNumberStreams` flags.
            let flags = MemoryLayout<AudioHardwareIOProcStreamUsage>.offset(of: \.mStreamIsOn)!
            for i in 0..<Int(usage.pointee.mNumberStreams) {
                bytes.storeBytes(of: 0, toByteOffset: flags + i * MemoryLayout<UInt32>.size, as: UInt32.self)
            }
            AudioObjectSetPropertyData(device, &address, 0, nil, size, usage)
        }
    }

    /// Passes on everything the device has delivered so far, and nothing after that. Quick, unlike `close()`.
    public func finish() {
        queue.sync {
            guard !isFinished else { return }
            passOn()
            resampler.finish(into: handler)
            isFinished = true
        }
    }

    /// Turns the device off. Waits for the hardware.
    public func close() {
        guard let procID else { return }
        self.procID = nil
        AudioDeviceStop(device, procID)
        AudioDeviceDestroyIOProcID(device, procID)
        if let rateListener {
            var address = Self.nominalRate
            AudioObjectRemovePropertyListenerBlock(device, &address, queue, rateListener)
        }
        rateListener = nil
    }

    private func passOn() {
        guard !isFinished else { return }
        ring.read { resampler.convert($0, into: handler) }
    }

    private func sampleRateChanged() {
        guard !isFinished, let rate = try? Self.inputFormat(of: device).mSampleRate, rate != resampler.rate,
              let next = try? Resampler(from: rate)
        else { return }
        passOn()
        resampler.finish(into: handler)
        resampler = next
    }

    private static func check(_ status: OSStatus) throws {
        guard status == noErr else { throw Failure.coreAudio(status) }
    }

    /// The format of the device's first input stream, as Core Audio hands it to apps.
    private static func inputFormat(of device: AudioDeviceID) throws -> AudioStreamBasicDescription {
        var address = AudioObjectPropertyAddress(
            mSelector: kAudioDevicePropertyStreams, mScope: kAudioDevicePropertyScopeInput,
            mElement: kAudioObjectPropertyElementMain
        )
        var size: UInt32 = 0
        try check(AudioObjectGetPropertyDataSize(device, &address, 0, nil, &size))
        var streams = [AudioStreamID](repeating: 0, count: Int(size) / MemoryLayout<AudioStreamID>.size)
        guard !streams.isEmpty else { throw Failure.unsupportedFormat }
        try check(AudioObjectGetPropertyData(device, &address, 0, nil, &size, &streams))

        address.mSelector = kAudioStreamPropertyVirtualFormat
        address.mScope = kAudioObjectPropertyScopeGlobal
        var format = AudioStreamBasicDescription()
        size = UInt32(MemoryLayout<AudioStreamBasicDescription>.size)
        try check(AudioObjectGetPropertyData(streams[0], &address, 0, nil, &size, &format))
        guard format.mFormatID == kAudioFormatLinearPCM, format.mFormatFlags & kAudioFormatFlagIsFloat != 0,
              format.mFormatFlags & kAudioFormatFlagIsBigEndian == 0, format.mBitsPerChannel == 32,
              format.mSampleRate > 0, format.mChannelsPerFrame > 0
        else { throw Failure.unsupportedFormat }
        return format
    }
}

/// Carries the first channel from a real-time writer to one reader. Neither allocates or waits for the
/// other's work; the lock covers two integers.
public final class SampleRing: @unchecked Sendable {
    private struct Position {
        /// Frames since the start. They only grow, so their difference is what is waiting.
        var written = 0
        var read = 0
    }

    private let frames: UnsafeMutableBufferPointer<Float>
    private let position = OSAllocatedUnfairLock(initialState: Position())

    public init(frames count: Int) {
        frames = .allocate(capacity: max(1, count))
        frames.initialize(repeating: 0)
    }

    deinit { frames.deallocate() }

    public var hasDelivered: Bool { position.withLock { $0.written > 0 } }

    /// Takes one sample out of every `stride`. Drops what doesn't fit, rather than wait or overwrite.
    public func write(_ source: UnsafePointer<Float>, stride: Int, frames count: Int) {
        let now = position.withLock { $0 }
        let count = min(count, frames.count - (now.written - now.read))
        guard count > 0 else { return }
        var index = now.written % frames.count
        for i in 0..<count {
            frames[index] = source[i * stride]
            index += 1
            if index == frames.count { index = 0 }
        }
        position.withLock { $0.written += count }
    }

    /// Calls `body` with everything waiting: once, or twice where the buffer wraps around.
    public func read(_ body: (UnsafeBufferPointer<Float>) -> Void) {
        while true {
            let now = position.withLock { $0 }
            let start = now.read % frames.count
            let count = min(now.written - now.read, frames.count - start)
            guard count > 0 else { return }
            body(UnsafeBufferPointer(rebasing: frames[start..<(start + count)]))
            position.withLock { $0.read += count }
        }
    }
}

/// Converts mono float audio at the device's rate to 16 kHz 16-bit.
private final class Resampler {
    let rate: Double
    private static let target = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 16_000, channels: 1, interleaved: true)!
    private static let piece: AVAudioFrameCount = 4_096
    private let converter: AVAudioConverter
    private let input: AVAudioPCMBuffer
    private let output: AVAudioPCMBuffer

    init(from rate: Double) throws {
        guard let source = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: rate, channels: 1, interleaved: false),
              let converter = AVAudioConverter(from: source, to: Self.target),
              let input = AVAudioPCMBuffer(pcmFormat: source, frameCapacity: Self.piece),
              let output = AVAudioPCMBuffer(
                  pcmFormat: Self.target, frameCapacity: AVAudioFrameCount(Double(Self.piece) * 16_000 / rate) + 256
              )
        else { throw DeviceInput.Failure.unsupportedFormat }
        self.rate = rate
        self.converter = converter
        self.input = input
        self.output = output
    }

    func convert(_ samples: UnsafeBufferPointer<Float>, into handler: (UnsafeBufferPointer<Int16>) -> Void) {
        var rest = samples[...]
        while !rest.isEmpty {
            let piece = rest.prefix(Int(Self.piece))
            rest = rest.dropFirst(piece.count)
            input.floatChannelData![0].update(from: UnsafeBufferPointer(rebasing: piece).baseAddress!, count: piece.count)
            input.frameLength = AVAudioFrameCount(piece.count)
            run(input, into: handler)
        }
    }

    /// The last samples, which the converter holds back until it knows that nothing follows.
    func finish(into handler: (UnsafeBufferPointer<Int16>) -> Void) {
        run(nil, into: handler)
    }

    private func run(_ buffer: AVAudioPCMBuffer?, into handler: (UnsafeBufferPointer<Int16>) -> Void) {
        nonisolated(unsafe) var next = buffer
        let isLast = buffer == nil
        while true {
            output.frameLength = 0
            var error: NSError?
            let status = converter.convert(to: output, error: &error) { _, state in
                guard let ready = next else {
                    state.pointee = isLast ? .endOfStream : .noDataNow
                    return nil
                }
                next = nil
                state.pointee = .haveData
                return ready
            }
            guard status != .error, output.frameLength > 0, let samples = output.int16ChannelData else { return }
            handler(UnsafeBufferPointer(start: samples[0], count: Int(output.frameLength)))
            if status != .haveData { return }
        }
    }
}
