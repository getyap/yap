import CoreAudio
import Foundation

/// A physical or virtual macOS audio input device.
struct AudioInputDevice: Identifiable, Hashable, Sendable {
    enum Transport: String, Sendable {
        case builtIn
        case usb
        case bluetooth
        case virtual
        case other
    }

    let id: String          // CoreAudio UID (stable across reboots)
    let deviceID: AudioDeviceID
    let name: String
    let transport: Transport
    let isDefault: Bool
}

/// Enumerates macOS audio input devices and observes live CoreAudio device changes
/// so Yap can pin a specific mic (avoiding AirPods HFP drops) and display the
/// Wispr-style "Using <Mic>" HUD pill whenever the active audio input switches.
@MainActor
final class AudioDeviceManager {
    private(set) var devices: [AudioInputDevice] = []
    private var selectedUID: String?
    private var lastActiveUID: String?
    private var lastActiveName: String?

    var onDevicesChanged: (([AudioInputDevice]) -> Void)?
    var onActiveDeviceChanged: ((AudioInputDevice) -> Void)?

    private var devicesListenerBlock: AudioObjectPropertyListenerBlock?
    private var defaultInputListenerBlock: AudioObjectPropertyListenerBlock?

    private var isReady = false
    private var refreshScheduled = false

    /// The process's first CoreAudio call blocks for ~40 ms while the HAL connects, so that happens
    /// off the main thread and the device list follows a moment after launch.
    init(selectedUID: String?) {
        self.selectedUID = selectedUID
        Task.detached(priority: .userInitiated) { [weak self] in
            _ = Self.defaultInputDeviceID()
            await self?.becomeReady()
        }
    }

    private func becomeReady() {
        guard !isReady else { return }
        isReady = true
        // Listen first so a change during the initial scan isn't missed.
        installListeners()
        refresh(notifySwitch: false)
    }

    /// Plugging in a mic changes both the device list and the default input: scan once for the pair.
    private func scheduleRefresh() {
        guard !refreshScheduled else { return }
        refreshScheduled = true
        Task { @MainActor [weak self] in
            self?.refreshScheduled = false
            self?.refresh(notifySwitch: true)
        }
    }

    deinit {
        removeListeners()
    }

    func setSelectedUID(_ uid: String?, notifyIfChanged: Bool = true) {
        selectedUID = uid
        refresh(notifySwitch: notifyIfChanged)
    }

    func activeDevice() -> AudioInputDevice? {
        // Dictating within milliseconds of launch must still honor the pinned mic.
        becomeReady()
        if let uid = selectedUID, let pinned = devices.first(where: { $0.id == uid }) {
            return pinned
        }
        return devices.first(where: \.isDefault) ?? devices.first
    }

    func refresh(notifySwitch: Bool) {
        guard isReady else { return }
        let updated = Self.enumerateInputDevices()
        let devicesChanged = (updated != devices)
        devices = updated
        if devicesChanged {
            onDevicesChanged?(updated)
        }

        guard let active = activeDevice() else { return }
        let changed = (lastActiveUID != nil) && (active.id != lastActiveUID || active.name != lastActiveName)
        lastActiveUID = active.id
        lastActiveName = active.name

        if notifySwitch && changed {
            onActiveDeviceChanged?(active)
        }
    }

    // MARK: - CoreAudio Listeners

    private func installListeners() {
        var devicesAddr = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDevices,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        let devBlock: AudioObjectPropertyListenerBlock = { [weak self] _, _ in
            Task { @MainActor [weak self] in
                self?.scheduleRefresh()
            }
        }
        if AudioObjectAddPropertyListenerBlock(AudioObjectID(kAudioObjectSystemObject), &devicesAddr, DispatchQueue.main, devBlock) == noErr {
            devicesListenerBlock = devBlock
        }

        var defaultAddr = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDefaultInputDevice,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        let defBlock: AudioObjectPropertyListenerBlock = { [weak self] _, _ in
            Task { @MainActor [weak self] in
                self?.scheduleRefresh()
            }
        }
        if AudioObjectAddPropertyListenerBlock(AudioObjectID(kAudioObjectSystemObject), &defaultAddr, DispatchQueue.main, defBlock) == noErr {
            defaultInputListenerBlock = defBlock
        }
    }

    nonisolated private func removeListeners() {
        // Safe best-effort teardown (AudioDeviceManager lives for app lifetime).
    }

    // MARK: - CoreAudio Enumeration

    nonisolated static func defaultInputDeviceID() -> AudioDeviceID {
        var addr = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDefaultInputDevice,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var devID = AudioDeviceID(kAudioObjectUnknown)
        var size = UInt32(MemoryLayout<AudioDeviceID>.size)
        _ = AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &addr, 0, nil, &size, &devID)
        return devID
    }

    static func enumerateInputDevices() -> [AudioInputDevice] {
        var addr = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDevices,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var dataSize: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(AudioObjectID(kAudioObjectSystemObject), &addr, 0, nil, &dataSize) == noErr,
              dataSize > 0
        else { return [] }

        let count = Int(dataSize) / MemoryLayout<AudioDeviceID>.size
        var ids = [AudioDeviceID](repeating: 0, count: count)
        guard AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &addr, 0, nil, &dataSize, &ids) == noErr else {
            return []
        }

        let defaultID = defaultInputDeviceID()
        var result: [AudioInputDevice] = []
        for id in ids {
            guard hasInputChannels(deviceID: id),
                  isAlive(deviceID: id),
                  !isHidden(deviceID: id),
                  canBeDefaultInput(deviceID: id),
                  let uid = stringProperty(deviceID: id, selector: kAudioDevicePropertyDeviceUID),
                  let name = stringProperty(deviceID: id, selector: kAudioObjectPropertyName),
                  !uid.isEmpty, !name.isEmpty,
                  !uid.hasPrefix("CADefaultDeviceAggregate-"),
                  !name.hasPrefix("CADefaultDeviceAggregate-")
            else { continue }

            let transport = transportType(deviceID: id)
            result.append(AudioInputDevice(
                id: uid,
                deviceID: id,
                name: name,
                transport: transport,
                isDefault: id == defaultID
            ))
        }

        return result.sorted { a, b in
            if a.isDefault != b.isDefault { return a.isDefault }
            let rank: (AudioInputDevice.Transport) -> Int = { t in
                switch t {
                case .builtIn: return 0
                case .usb: return 1
                case .bluetooth: return 2
                case .other: return 3
                case .virtual: return 4
                }
            }
            let ra = rank(a.transport), rb = rank(b.transport)
            if ra != rb { return ra < rb }
            return a.name.localizedCaseInsensitiveCompare(b.name) == .orderedAscending
        }
    }

    private static func uint32Property(
        deviceID: AudioDeviceID,
        selector: AudioObjectPropertySelector,
        scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeGlobal
    ) -> UInt32? {
        var addr = AudioObjectPropertyAddress(
            mSelector: selector,
            mScope: scope,
            mElement: kAudioObjectPropertyElementMain
        )
        guard AudioObjectHasProperty(deviceID, &addr) else { return nil }
        var val: UInt32 = 0
        var size = UInt32(MemoryLayout<UInt32>.size)
        guard AudioObjectGetPropertyData(deviceID, &addr, 0, nil, &size, &val) == noErr else {
            return nil
        }
        return val
    }

    private static func isAlive(deviceID: AudioDeviceID) -> Bool {
        (uint32Property(deviceID: deviceID, selector: kAudioDevicePropertyDeviceIsAlive) ?? 1) != 0
    }

    private static func isHidden(deviceID: AudioDeviceID) -> Bool {
        (uint32Property(deviceID: deviceID, selector: kAudioDevicePropertyIsHidden) ?? 0) != 0
    }

    private static func canBeDefaultInput(deviceID: AudioDeviceID) -> Bool {
        (uint32Property(
            deviceID: deviceID,
            selector: kAudioDevicePropertyDeviceCanBeDefaultDevice,
            scope: kAudioDevicePropertyScopeInput
        ) ?? 1) != 0
    }

    private static func hasInputChannels(deviceID: AudioDeviceID) -> Bool {
        var addr = AudioObjectPropertyAddress(
            mSelector: kAudioDevicePropertyStreamConfiguration,
            mScope: kAudioDevicePropertyScopeInput,
            mElement: kAudioObjectPropertyElementMain
        )
        var dataSize: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(deviceID, &addr, 0, nil, &dataSize) == noErr,
              dataSize >= MemoryLayout<AudioBufferList>.size
        else { return false }

        let raw = UnsafeMutableRawPointer.allocate(byteCount: Int(dataSize), alignment: MemoryLayout<AudioBufferList>.alignment)
        defer { raw.deallocate() }
        guard AudioObjectGetPropertyData(deviceID, &addr, 0, nil, &dataSize, raw) == noErr else {
            return false
        }
        let listPtr = UnsafeMutableAudioBufferListPointer(raw.assumingMemoryBound(to: AudioBufferList.self))
        return listPtr.reduce(0) { $0 + Int($1.mNumberChannels) } > 0
    }

    private static func stringProperty(deviceID: AudioDeviceID, selector: AudioObjectPropertySelector) -> String? {
        var addr = AudioObjectPropertyAddress(
            mSelector: selector,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var cfStr: Unmanaged<CFString>?
        var size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
        guard AudioObjectGetPropertyData(deviceID, &addr, 0, nil, &size, &cfStr) == noErr,
              let str = cfStr?.takeRetainedValue()
        else { return nil }
        return str as String
    }

    private static func transportType(deviceID: AudioDeviceID) -> AudioInputDevice.Transport {
        var addr = AudioObjectPropertyAddress(
            mSelector: kAudioDevicePropertyTransportType,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var raw: UInt32 = 0
        var size = UInt32(MemoryLayout<UInt32>.size)
        guard AudioObjectGetPropertyData(deviceID, &addr, 0, nil, &size, &raw) == noErr else {
            return .other
        }
        switch raw {
        case kAudioDeviceTransportTypeBuiltIn: return .builtIn
        case kAudioDeviceTransportTypeUSB: return .usb
        case kAudioDeviceTransportTypeBluetooth, kAudioDeviceTransportTypeBluetoothLE: return .bluetooth
        case kAudioDeviceTransportTypeVirtual, kAudioDeviceTransportTypeAggregate: return .virtual
        default: return .other
        }
    }
}
