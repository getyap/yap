import CoreAudio
import Foundation
// Makes BlackHole the default input and output, once coreaudiod has loaded it.
func name(_ id: AudioDeviceID) -> String { var a = AudioObjectPropertyAddress(mSelector: kAudioObjectPropertyName, mScope: kAudioObjectPropertyScopeGlobal, mElement: 0), s: Unmanaged<CFString>?, n = UInt32(8); return AudioObjectGetPropertyData(id, &a, 0, nil, &n, &s) == noErr ? s!.takeRetainedValue() as String : "?" }
func devices() -> [AudioDeviceID] { var a = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDevices, mScope: kAudioObjectPropertyScopeGlobal, mElement: 0), n: UInt32 = 0; AudioObjectGetPropertyDataSize(1, &a, 0, nil, &n); var ids = [AudioDeviceID](repeating: 0, count: Int(n) / 4); AudioObjectGetPropertyData(1, &a, 0, nil, &n, &ids); return ids }
for _ in 0..<40 {
    if var hole = devices().first(where: { name($0).hasPrefix("BlackHole") }) {
        for s in [kAudioHardwarePropertyDefaultInputDevice, kAudioHardwarePropertyDefaultOutputDevice] { var a = AudioObjectPropertyAddress(mSelector: s, mScope: kAudioObjectPropertyScopeGlobal, mElement: 0); print("set:", AudioObjectSetPropertyData(1, &a, 0, nil, 4, &hole)) }
        print("devices:", devices().map(name)); exit(0)
    }
    usleep(500_000)
}
print("no BlackHole; devices:", devices().map(name)); exit(1)
