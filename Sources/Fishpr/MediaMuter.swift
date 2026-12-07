import AudioToolbox
import CoreAudio
import Foundation

/// Temporarily mutes (or ducks if mute isn't settable) macOS system audio output
/// while dictating, always restoring the exact previous state when dictation ends.
@MainActor
final class MediaMuter {
    private enum SavedState {
        case muted(deviceID: AudioDeviceID, element: AudioObjectPropertyElement)
        case ducked(deviceID: AudioDeviceID, previousVolume: Float32)
    }

    private var saved: SavedState?

    /// Mutes system output if it is not already muted. Safe to call repeatedly.
    func muteForDictation() {
        guard saved == nil else { return }
        let devID = defaultOutputDeviceID()
        guard devID != AudioDeviceID(kAudioObjectUnknown) else { return }

        // Prefer hardware output mute on main element (0), then channel 1.
        for element: AudioObjectPropertyElement in [kAudioObjectPropertyElementMain, 1] {
            var addr = AudioObjectPropertyAddress(
                mSelector: kAudioDevicePropertyMute,
                mScope: kAudioDevicePropertyScopeOutput,
                mElement: element
            )
            var isSettable: DarwinBoolean = false
            guard AudioObjectHasProperty(devID, &addr),
                  AudioObjectIsPropertySettable(devID, &addr, &isSettable) == noErr,
                  isSettable.boolValue
            else { continue }

            var currentMute: UInt32 = 0
            var size = UInt32(MemoryLayout<UInt32>.size)
            guard AudioObjectGetPropertyData(devID, &addr, 0, nil, &size, &currentMute) == noErr else {
                continue
            }
            // Already muted by user -> leave untouched.
            if currentMute != 0 { return }

            var muteOn: UInt32 = 1
            if AudioObjectSetPropertyData(devID, &addr, 0, nil, size, &muteOn) == noErr {
                saved = .muted(deviceID: devID, element: element)
                return
            }
        }

        // Fallback for output devices without a settable mute property: duck virtual main volume to 0.
        var volAddr = AudioObjectPropertyAddress(
            mSelector: kAudioHardwareServiceDeviceProperty_VirtualMainVolume,
            mScope: kAudioDevicePropertyScopeOutput,
            mElement: kAudioObjectPropertyElementMain
        )
        var isSettable: DarwinBoolean = false
        guard AudioObjectHasProperty(devID, &volAddr),
              AudioObjectIsPropertySettable(devID, &volAddr, &isSettable) == noErr,
              isSettable.boolValue
        else { return }

        var currentVol: Float32 = 0
        var size = UInt32(MemoryLayout<Float32>.size)
        guard AudioObjectGetPropertyData(devID, &volAddr, 0, nil, &size, &currentVol) == noErr,
              currentVol > 0.001
        else { return }

        var zero: Float32 = 0
        if AudioObjectSetPropertyData(devID, &volAddr, 0, nil, size, &zero) == noErr {
            saved = .ducked(deviceID: devID, previousVolume: currentVol)
        }
    }

    /// Restores output mute/volume to its prior state.
    func restore() {
        guard let state = saved else { return }
        saved = nil

        switch state {
        case .muted(let devID, let element):
            var addr = AudioObjectPropertyAddress(
                mSelector: kAudioDevicePropertyMute,
                mScope: kAudioDevicePropertyScopeOutput,
                mElement: element
            )
            var muteOff: UInt32 = 0
            let size = UInt32(MemoryLayout<UInt32>.size)
            _ = AudioObjectSetPropertyData(devID, &addr, 0, nil, size, &muteOff)

        case .ducked(let devID, var previousVolume):
            var addr = AudioObjectPropertyAddress(
                mSelector: kAudioHardwareServiceDeviceProperty_VirtualMainVolume,
                mScope: kAudioDevicePropertyScopeOutput,
                mElement: kAudioObjectPropertyElementMain
            )
            let size = UInt32(MemoryLayout<Float32>.size)
            _ = AudioObjectSetPropertyData(devID, &addr, 0, nil, size, &previousVolume)
        }
    }

    private func defaultOutputDeviceID() -> AudioDeviceID {
        var addr = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDefaultOutputDevice,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var devID = AudioDeviceID(kAudioObjectUnknown)
        var size = UInt32(MemoryLayout<AudioDeviceID>.size)
        _ = AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &addr, 0, nil, &size, &devID)
        return devID
    }
}
