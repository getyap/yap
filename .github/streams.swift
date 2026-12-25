import CoreAudio
import Foundation
// Prints whether BlackHole's input and output streams are doing IO, for whichever app is using it.
func get<T>(_ id: AudioObjectID, _ s: AudioObjectPropertySelector, _ scope: AudioObjectPropertyScope, _ v: inout T) -> OSStatus { var a = AudioObjectPropertyAddress(mSelector: s, mScope: scope, mElement: 0), n = UInt32(MemoryLayout<T>.size); return AudioObjectGetPropertyData(id, &a, 0, nil, &n, &v) }
func list(_ id: AudioObjectID, _ s: AudioObjectPropertySelector, _ scope: AudioObjectPropertyScope) -> [UInt32] { var a = AudioObjectPropertyAddress(mSelector: s, mScope: scope, mElement: 0), n: UInt32 = 0; AudioObjectGetPropertyDataSize(id, &a, 0, nil, &n); var ids = [UInt32](repeating: 0, count: Int(n) / 4); AudioObjectGetPropertyData(id, &a, 0, nil, &n, &ids); return ids }
func name(_ id: AudioObjectID) -> String { var s: Unmanaged<CFString>?; return get(id, kAudioObjectPropertyName, kAudioObjectPropertyScopeGlobal, &s) == noErr ? s!.takeRetainedValue() as String : "?" }
guard let hole = list(1, kAudioHardwarePropertyDevices, kAudioObjectPropertyScopeGlobal).first(where: { name($0).hasPrefix("BlackHole") }) else { print("no BlackHole"); exit(1) }
func active(_ scope: AudioObjectPropertyScope) -> [UInt32] { list(hole, kAudioDevicePropertyStreams, scope).map { var on: UInt32 = 99; _ = get($0, kAudioStreamPropertyIsActive, kAudioObjectPropertyScopeGlobal, &on); return on } }
func running(_ s: AudioObjectPropertySelector, _ scope: AudioObjectPropertyScope) -> UInt32 { var on: UInt32 = 99; _ = get(hole, s, scope, &on); return on }
// Every process that has audio open, and in which direction (macOS 14.2 and later).
var procs: [String] = []
for p in list(1, kAudioHardwarePropertyProcessObjectList, kAudioObjectPropertyScopeGlobal) {
    var pid: pid_t = 0, i: UInt32 = 0, o: UInt32 = 0
    _ = get(p, kAudioProcessPropertyPID, kAudioObjectPropertyScopeGlobal, &pid); _ = get(p, kAudioProcessPropertyIsRunningInput, kAudioObjectPropertyScopeGlobal, &i); _ = get(p, kAudioProcessPropertyIsRunningOutput, kAudioObjectPropertyScopeGlobal, &o)
    if i + o > 0 { procs.append("pid \(pid) input \(i) output \(o)") }
}
print("input streams \(active(kAudioObjectPropertyScopeInput)) output streams \(active(kAudioObjectPropertyScopeOutput)) running somewhere \(running(kAudioDevicePropertyDeviceIsRunningSomewhere, kAudioObjectPropertyScopeGlobal)); \(procs.isEmpty ? "no process" : procs.joined(separator: ", "))")
