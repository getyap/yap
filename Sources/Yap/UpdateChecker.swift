import AppKit
import Foundation
import YapCore

/// Lightweight native GitHub Releases updater (zero external frameworks).
/// Checks `getyap/yap` releases and can download, replace, and relaunch `Yap.app`
/// directly from the release `.dmg` (or `.zip` fallback).
@MainActor
final class UpdateChecker {
    static let repo = "getyap/yap"

    struct ReleaseInfo: Equatable, Sendable {
        let version: String
        let htmlURL: URL
        let downloadAssetURL: URL?
        let notes: String
    }

    enum State: Equatable {
        case idle
        case checking
        case upToDate(current: String)
        case available(ReleaseInfo)
        case installing(String)
        case failed(String)
    }

    /// Ephemeral session so update checks and downloads never populate `URLCache` or `HTTPStorages`.
    private static let session: URLSession = {
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = nil
        config.requestCachePolicy = .reloadIgnoringLocalCacheData
        config.httpCookieStorage = nil
        config.httpShouldSetCookies = false
        config.urlCredentialStorage = nil
        return URLSession(configuration: config)
    }()

    static var currentVersion: String {
        (Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String) ?? "0.8.0"
    }

    static func checkForUpdates() async -> State {
        guard let latest = URL(string: "https://api.github.com/repos/\(repo)/releases/latest") else {
            return .failed("Invalid release URL")
        }
        let url = TestSeams.resolveURL(TestSeams.value("YAP_UPDATE_API_URL"), default: latest)
        var req = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 10)
        req.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
        req.setValue("no-cache", forHTTPHeaderField: "Cache-Control")
        req.setValue("yap/\(currentVersion)", forHTTPHeaderField: "User-Agent")

        do {
            let (data, resp) = try await session.data(for: req)
            if let http = resp as? HTTPURLResponse {
                if http.statusCode == 404 {
                    return .upToDate(current: currentVersion)
                }
                guard (200..<300).contains(http.statusCode) else {
                    return .failed("GitHub API returned HTTP \(http.statusCode)")
                }
            }
            struct GHAsset: Decodable {
                let name: String
                let browser_download_url: String
            }
            struct GHRelease: Decodable {
                let tag_name: String
                let html_url: String
                let body: String?
                let assets: [GHAsset]
            }
            let release = try JSONDecoder().decode(GHRelease.self, from: data)
            let remoteVer = normalizeVersion(release.tag_name)
            guard let htmlURL = URL(string: release.html_url) else {
                return .failed("Invalid release link")
            }

            if isNewer(remote: remoteVer, than: currentVersion) {
                let dmgAsset = release.assets.first(where: { $0.name.lowercased().hasSuffix(".dmg") })
                    .flatMap({ URL(string: $0.browser_download_url) })
                let zipAsset = release.assets.first(where: { $0.name.lowercased().hasSuffix(".zip") })
                    .flatMap({ URL(string: $0.browser_download_url) })
                guard let assetURL = dmgAsset ?? zipAsset else {
                    // Don't advertise a release on macOS until its macOS installer asset is published.
                    return .upToDate(current: currentVersion)
                }
                let info = ReleaseInfo(
                    version: remoteVer,
                    htmlURL: htmlURL,
                    downloadAssetURL: assetURL,
                    notes: release.body ?? ""
                )
                return .available(info)
            } else {
                return .upToDate(current: currentVersion)
            }
        } catch {
            return .failed(error.localizedDescription)
        }
    }

    /// Downloads the release `.dmg` (or `.zip`), replaces the installed `.app`, and relaunches Yap.
    /// Returns `true` if the self-update helper was launched (app is terminating), or `false` if it opened the release page instead.
    @discardableResult
    static func downloadAndInstall(
        _ release: ReleaseInfo,
        onStatus: (@MainActor (String) -> Void)? = nil
    ) async throws -> Bool {
        guard let assetURL = release.downloadAssetURL else {
            NSWorkspace.shared.open(release.htmlURL)
            return false
        }

        let isDmg = assetURL.pathExtension.lowercased() == "dmg"
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("yap-update-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        let archivePath = tmpDir.appendingPathComponent(isDmg ? "yap.dmg" : "yap.zip")

        onStatus?("Downloading v\(release.version)…")
        let (downloadedURL, resp) = try await session.download(from: assetURL)
        if let http = resp as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
            throw NSError(domain: "UpdateChecker", code: http.statusCode, userInfo: [
                NSLocalizedDescriptionKey: "Download failed (HTTP \(http.statusCode))"
            ])
        }
        try FileManager.default.moveItem(at: downloadedURL, to: archivePath)

        onStatus?("Unpacking v\(release.version)…")
        let extractDir = tmpDir.appendingPathComponent("extracted", isDirectory: true)
        try FileManager.default.createDirectory(at: extractDir, withIntermediateDirectories: true)
        let candidateApp = extractDir.appendingPathComponent("Yap.app")

        if isDmg {
            let mountDir = tmpDir.appendingPathComponent("mnt", isDirectory: true)
            try FileManager.default.createDirectory(at: mountDir, withIntermediateDirectories: true)
            let attach = Process()
            attach.executableURL = URL(fileURLWithPath: "/usr/bin/hdiutil")
            attach.arguments = [
                "attach", archivePath.path,
                "-nobrowse", "-readonly", "-noverify",
                "-mountpoint", mountDir.path
            ]
            attach.standardOutput = FileHandle.nullDevice
            attach.standardError = FileHandle.nullDevice
            try attach.run()
            attach.waitUntilExit()
            guard attach.terminationStatus == 0 else {
                throw NSError(domain: "UpdateChecker", code: Int(attach.terminationStatus), userInfo: [
                    NSLocalizedDescriptionKey: "Couldn't mount update disk image."
                ])
            }
            defer {
                let detach = Process()
                detach.executableURL = URL(fileURLWithPath: "/usr/bin/hdiutil")
                detach.arguments = ["detach", mountDir.path, "-force"]
                detach.standardOutput = FileHandle.nullDevice
                detach.standardError = FileHandle.nullDevice
                try? detach.run()
                detach.waitUntilExit()
            }

            let mountedApp = mountDir.appendingPathComponent("Yap.app")
            guard FileManager.default.fileExists(atPath: mountedApp.path) else {
                throw NSError(domain: "UpdateChecker", code: 1, userInfo: [
                    NSLocalizedDescriptionKey: "Disk image did not contain Yap.app."
                ])
            }
            // Copy using ditto to preserve macOS bundle metadata and code signatures.
            let copyProc = Process()
            copyProc.executableURL = URL(fileURLWithPath: "/usr/bin/ditto")
            copyProc.arguments = [mountedApp.path, candidateApp.path]
            try copyProc.run()
            copyProc.waitUntilExit()
            guard copyProc.terminationStatus == 0 else {
                throw NSError(domain: "UpdateChecker", code: Int(copyProc.terminationStatus), userInfo: [
                    NSLocalizedDescriptionKey: "Couldn't copy Yap.app from update image."
                ])
            }
        } else {
            let proc = Process()
            proc.executableURL = URL(fileURLWithPath: "/usr/bin/ditto")
            proc.arguments = ["-xk", archivePath.path, extractDir.path]
            try proc.run()
            proc.waitUntilExit()
            guard proc.terminationStatus == 0 else {
                throw NSError(domain: "UpdateChecker", code: Int(proc.terminationStatus), userInfo: [
                    NSLocalizedDescriptionKey: "Couldn't unpack update archive."
                ])
            }
        }

        guard FileManager.default.fileExists(atPath: candidateApp.path) else {
            throw NSError(domain: "UpdateChecker", code: 1, userInfo: [
                NSLocalizedDescriptionKey: "Update archive did not contain Yap.app."
            ])
        }

        // Determine target install bundle (current bundle if inside .app, else /Applications/Yap.app).
        let targetApp: URL = Bundle.main.bundleURL.pathExtension == "app"
            ? Bundle.main.bundleURL
            : URL(fileURLWithPath: "/Applications/Yap.app")

        onStatus?("Installing & relaunching…")

        // Spawn a detached shell script that waits for this PID to exit, swaps the bundle, and relaunches.
        let pid = ProcessInfo.processInfo.processIdentifier
        let script = """
        while kill -0 \(pid) 2>/dev/null; do sleep 0.1; done
        xattr -dr com.apple.quarantine "\(candidateApp.path)" 2>/dev/null || true
        rm -rf "\(targetApp.path)"
        mv "\(candidateApp.path)" "\(targetApp.path)"
        rm -rf "\(tmpDir.path)"
        open "\(targetApp.path)"
        """
        let helper = Process()
        helper.executableURL = URL(fileURLWithPath: "/bin/sh")
        helper.arguments = ["-c", script]
        try helper.run()

        NSApp.terminate(nil)
        return true
    }

    static func normalizeVersion(_ raw: String) -> String {
        raw.trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: "^[vV]", with: "", options: .regularExpression)
    }

    static func isNewer(remote: String, than local: String) -> Bool {
        let r = normalizeVersion(remote).split(separator: ".").compactMap { Int($0) }
        let l = normalizeVersion(local).split(separator: ".").compactMap { Int($0) }
        let n = max(r.count, l.count)
        for i in 0..<n {
            let rv = i < r.count ? r[i] : 0
            let lv = i < l.count ? l[i] : 0
            if rv != lv { return rv > lv }
        }
        return false
    }
}
