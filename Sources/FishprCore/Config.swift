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

    public static let `default` = AppConfig(
        shortcutMode: .hold,
        pushToTalk: .defaultPushToTalk,
        pasteLast: .defaultPasteLast,
        confirmDelete: true
    )

    public init(
        shortcutMode: ShortcutMode = .hold,
        pushToTalk: ShortcutBinding = .defaultPushToTalk,
        pasteLast: ShortcutBinding = .defaultPasteLast,
        confirmDelete: Bool = true
    ) {
        self.shortcutMode = shortcutMode
        self.pushToTalk = pushToTalk
        self.pasteLast = pasteLast
        self.confirmDelete = confirmDelete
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
