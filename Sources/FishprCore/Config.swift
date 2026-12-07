import Foundation

/// How the global shortcut starts and stops recording.
public enum ShortcutMode: String, Codable, Sendable, CaseIterable {
    /// Hold the shortcut while speaking; release stops and transcribes.
    case hold
    /// Press once to start, press again to stop and transcribe.
    case toggle

    public var isToggle: Bool { self == .toggle }
}

/// Persisted user settings in `~/Library/Application Support/fishpr/config.json`.
public struct AppConfig: Codable, Equatable, Sendable {
    public var shortcutMode: ShortcutMode
    public var pushToTalk: ShortcutBinding
    public var pasteLast: ShortcutBinding
    public var confirmDelete: Bool
    /// CoreAudio device UID of pinned microphone, or `nil` for System Default (Auto).
    public var selectedMicUID: String?
    /// Play subtle start/stop audio cues when dictation starts and finishes.
    public var soundEffectsEnabled: Bool
    /// Mute system audio output while dictating so speakers don't bleed into the mic.
    public var muteMediaWhileDictating: Bool
    /// Automatically fall back to Apple's on-device Speech recognizer when offline/unreachable.
    public var offlineFallbackEnabled: Bool
    /// Inspect surrounding text via Accessibility to fix spacing and mid-sentence casing.
    public var smartContextFormatting: Bool

    public static let `default` = AppConfig()

    public init(
        shortcutMode: ShortcutMode = .hold,
        pushToTalk: ShortcutBinding = .defaultPushToTalk,
        pasteLast: ShortcutBinding = .defaultPasteLast,
        confirmDelete: Bool = true,
        selectedMicUID: String? = nil,
        soundEffectsEnabled: Bool = false,
        muteMediaWhileDictating: Bool = true,
        offlineFallbackEnabled: Bool = true,
        smartContextFormatting: Bool = true
    ) {
        self.shortcutMode = shortcutMode
        self.pushToTalk = pushToTalk
        self.pasteLast = pasteLast
        self.confirmDelete = confirmDelete
        self.selectedMicUID = selectedMicUID
        self.soundEffectsEnabled = soundEffectsEnabled
        self.muteMediaWhileDictating = muteMediaWhileDictating
        self.offlineFallbackEnabled = offlineFallbackEnabled
        self.smartContextFormatting = smartContextFormatting
    }

    enum CodingKeys: String, CodingKey {
        case shortcutMode
        case pushToTalk
        case pasteLast
        case confirmDelete
        case selectedMicUID
        case soundEffectsEnabled
        case muteMediaWhileDictating
        case offlineFallbackEnabled
        case smartContextFormatting
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        shortcutMode = try c.decodeIfPresent(ShortcutMode.self, forKey: .shortcutMode) ?? .hold
        pushToTalk = try c.decodeIfPresent(ShortcutBinding.self, forKey: .pushToTalk) ?? .defaultPushToTalk
        pasteLast = try c.decodeIfPresent(ShortcutBinding.self, forKey: .pasteLast) ?? .defaultPasteLast
        confirmDelete = try c.decodeIfPresent(Bool.self, forKey: .confirmDelete) ?? true
        selectedMicUID = try c.decodeIfPresent(String.self, forKey: .selectedMicUID)
        soundEffectsEnabled = try c.decodeIfPresent(Bool.self, forKey: .soundEffectsEnabled) ?? false
        muteMediaWhileDictating = try c.decodeIfPresent(Bool.self, forKey: .muteMediaWhileDictating) ?? true
        offlineFallbackEnabled = try c.decodeIfPresent(Bool.self, forKey: .offlineFallbackEnabled) ?? true
        smartContextFormatting = try c.decodeIfPresent(Bool.self, forKey: .smartContextFormatting) ?? true
    }
}

public enum AppPaths {
    /// `~/Library/Application Support/fishpr`
    public static func dataDir(fileManager: FileManager = .default) -> URL {
        let base = fileManager.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? fileManager.homeDirectoryForCurrentUser.appendingPathComponent("Library/Application Support", isDirectory: true)
        return base.appendingPathComponent("fishpr", isDirectory: true)
    }

    public static func historyDir(fileManager: FileManager = .default) -> URL {
        dataDir(fileManager: fileManager).appendingPathComponent("history", isDirectory: true)
    }

    public static func configFile(fileManager: FileManager = .default) -> URL {
        dataDir(fileManager: fileManager).appendingPathComponent("config.json", isDirectory: false)
    }
}

public enum ConfigStore {
    public static func load(from url: URL = AppPaths.configFile()) -> AppConfig {
        guard let data = try? Data(contentsOf: url),
              let config = try? JSONDecoder().decode(AppConfig.self, from: data)
        else {
            return .default
        }
        return config
    }

    public static func save(_ config: AppConfig, to url: URL = AppPaths.configFile()) throws {
        let dir = url.deletingLastPathComponent()
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let data = try encoder.encode(config)
        let tmp = dir.appendingPathComponent(".config.json.tmp")
        try data.write(to: tmp, options: .atomic)
        _ = try? FileManager.default.replaceItemAt(url, withItemAt: tmp)
        if !FileManager.default.fileExists(atPath: url.path) {
            try data.write(to: url, options: .atomic)
        }
    }
}
