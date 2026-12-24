import Foundation

/// Persisted user settings in `~/Library/Application Support/Yap/config.json`.
public struct AppConfig: Codable, Equatable, Sendable {
    /// Hold-to-talk shortcut (hold while speaking, release to paste). `nil` disables hold-to-talk.
    public var pushToTalk: ShortcutBinding?
    /// Hands-free shortcut (press once to start or lock in from hold, press again to stop). `nil` disables hands-free.
    public var handsFree: ShortcutBinding?
    /// Paste-last transcription shortcut.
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
    public var cleanupEnabled: Bool = false
    /// Show the Yap icon in the macOS menu bar.
    public var showMenuBarIcon: Bool
    /// The model that transcribes dictation (Models tab).
    public var transcriptionModel: TranscriptionModelID
    /// On-device model to use when Yap Cloud is unreachable (when `offlineFallbackEnabled`).
    public var fallbackModel: TranscriptionModelID

    public static let `default` = AppConfig()

    public init(
        pushToTalk: ShortcutBinding? = .defaultPushToTalk,
        handsFree: ShortcutBinding? = .defaultHandsFree,
        pasteLast: ShortcutBinding = .defaultPasteLast,
        confirmDelete: Bool = true,
        selectedMicUID: String? = nil,
        soundEffectsEnabled: Bool = false,
        muteMediaWhileDictating: Bool = true,
        offlineFallbackEnabled: Bool = true,
        smartContextFormatting: Bool = true,
        showMenuBarIcon: Bool = true,
        transcriptionModel: TranscriptionModelID = .cloud,
        fallbackModel: TranscriptionModelID = .appleSpeech
    ) {
        self.pushToTalk = pushToTalk
        self.handsFree = handsFree
        self.pasteLast = pasteLast
        self.confirmDelete = confirmDelete
        self.selectedMicUID = selectedMicUID
        self.soundEffectsEnabled = soundEffectsEnabled
        self.muteMediaWhileDictating = muteMediaWhileDictating
        self.offlineFallbackEnabled = offlineFallbackEnabled
        self.smartContextFormatting = smartContextFormatting
        self.showMenuBarIcon = showMenuBarIcon
        self.transcriptionModel = transcriptionModel
        self.fallbackModel = fallbackModel
    }

    enum CodingKeys: String, CodingKey {
        case pushToTalk
        case handsFree
        case pasteLast
        case confirmDelete
        case selectedMicUID
        case soundEffectsEnabled
        case muteMediaWhileDictating
        case offlineFallbackEnabled
        case smartContextFormatting
        case cleanupEnabled
        case showMenuBarIcon
        case transcriptionModel
        case fallbackModel
        // Legacy key from v0.1/v0.2 configs for seamless migration
        case shortcutMode
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        pasteLast = try c.decodeIfPresent(ShortcutBinding.self, forKey: .pasteLast) ?? .defaultPasteLast
        confirmDelete = try c.decodeIfPresent(Bool.self, forKey: .confirmDelete) ?? true
        selectedMicUID = try c.decodeIfPresent(String.self, forKey: .selectedMicUID)
        soundEffectsEnabled = try c.decodeIfPresent(Bool.self, forKey: .soundEffectsEnabled) ?? false
        muteMediaWhileDictating = try c.decodeIfPresent(Bool.self, forKey: .muteMediaWhileDictating) ?? true
        offlineFallbackEnabled = try c.decodeIfPresent(Bool.self, forKey: .offlineFallbackEnabled) ?? true
        smartContextFormatting = try c.decodeIfPresent(Bool.self, forKey: .smartContextFormatting) ?? true
        cleanupEnabled = try c.decodeIfPresent(Bool.self, forKey: .cleanupEnabled) ?? false
        showMenuBarIcon = try c.decodeIfPresent(Bool.self, forKey: .showMenuBarIcon) ?? true
        // `try?` so a model ID from a newer Yap (or a typo) falls back instead of resetting the whole config.
        transcriptionModel = (try? c.decodeIfPresent(TranscriptionModelID.self, forKey: .transcriptionModel)) ?? .cloud
        fallbackModel = (try? c.decodeIfPresent(TranscriptionModelID.self, forKey: .fallbackModel)) ?? .appleSpeech

        if c.contains(.handsFree) {
            pushToTalk = try c.decodeIfPresent(ShortcutBinding.self, forKey: .pushToTalk)?.normalized
            handsFree = try c.decodeIfPresent(ShortcutBinding.self, forKey: .handsFree)?.normalized
        } else {
            // Migrate legacy single-shortcut + shortcutMode config cleanly.
            let legacyMode = try c.decodeIfPresent(String.self, forKey: .shortcutMode)
            let legacyPTT = try c.decodeIfPresent(ShortcutBinding.self, forKey: .pushToTalk)?.normalized
            if legacyMode == "toggle", let legacyPTT {
                handsFree = legacyPTT
                pushToTalk = (legacyPTT == .defaultPushToTalk)
                    ? ShortcutBinding(keyCode: 61, modifiers: [], isModifierOnly: true) // Right ⌥
                    : .defaultPushToTalk
            } else if let legacyPTT {
                pushToTalk = legacyPTT
                handsFree = (legacyPTT == .defaultHandsFree)
                    ? ShortcutBinding(keyCode: 49, modifiers: [.control], isModifierOnly: false) // ⌃Space
                    : .defaultHandsFree
            } else {
                pushToTalk = .defaultPushToTalk
                handsFree = .defaultHandsFree
            }
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(pushToTalk, forKey: .pushToTalk)
        try c.encode(handsFree, forKey: .handsFree)
        try c.encode(pasteLast, forKey: .pasteLast)
        try c.encode(confirmDelete, forKey: .confirmDelete)
        try c.encodeIfPresent(selectedMicUID, forKey: .selectedMicUID)
        try c.encode(soundEffectsEnabled, forKey: .soundEffectsEnabled)
        try c.encode(muteMediaWhileDictating, forKey: .muteMediaWhileDictating)
        try c.encode(offlineFallbackEnabled, forKey: .offlineFallbackEnabled)
        try c.encode(smartContextFormatting, forKey: .smartContextFormatting)
        try c.encode(cleanupEnabled, forKey: .cleanupEnabled)
        try c.encode(showMenuBarIcon, forKey: .showMenuBarIcon)
        try c.encode(transcriptionModel, forKey: .transcriptionModel)
        try c.encode(fallbackModel, forKey: .fallbackModel)
    }
}

public enum AppPaths {
    /// `UserDefaults.standard`, or a plist inside `YAP_DATA_DIR` when that is set.
    public static var defaults: UserDefaults {
        guard let dir = TestSeams.dataDir else { return .standard }
        return UserDefaults(suiteName: dir.appendingPathComponent("defaults").path) ?? .standard
    }

    /// `~/Library/Application Support/Yap`
    public static func dataDir(fileManager: FileManager = .default) -> URL {
        if let override = TestSeams.dataDir { return override }
        let base = fileManager.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? fileManager.homeDirectoryForCurrentUser.appendingPathComponent("Library/Application Support", isDirectory: true)
        return base.appendingPathComponent("Yap", isDirectory: true)
    }

    /// One-time migration from legacy `~/Library/Application Support/fishpr` to `Yap`.
    public static func migrateLegacyDataIfNeeded(fileManager: FileManager = .default) {
        guard TestSeams.dataDir == nil else { return }
        let base = fileManager.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? fileManager.homeDirectoryForCurrentUser.appendingPathComponent("Library/Application Support", isDirectory: true)
        let newDir = base.appendingPathComponent("Yap", isDirectory: true)
        let legacyDir = base.appendingPathComponent("fishpr", isDirectory: true)
        guard !fileManager.fileExists(atPath: newDir.path),
              fileManager.fileExists(atPath: legacyDir.path)
        else { return }
        try? fileManager.moveItem(at: legacyDir, to: newDir)
    }

    public static func historyDir(fileManager: FileManager = .default) -> URL {
        dataDir(fileManager: fileManager).appendingPathComponent("history", isDirectory: true)
    }

    /// Downloaded on-device transcription models: `~/Library/Application Support/Yap/models`.
    public static func modelsDir(fileManager: FileManager = .default) -> URL {
        dataDir(fileManager: fileManager).appendingPathComponent("models", isDirectory: true)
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
