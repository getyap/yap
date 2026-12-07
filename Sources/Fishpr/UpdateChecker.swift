import AppKit
import Foundation

/// Lightweight native GitHub Releases updater (zero external frameworks).
/// Checks `mohiwalla/fishpr-mac` releases and can download, replace, and relaunch `fishpr.app`.
@MainActor
final class UpdateChecker {
    static let repo = "mohiwalla/fishpr-mac"

    struct ReleaseInfo: Equatable, Sendable {
        let version: String
        let htmlURL: URL
        let zipAssetURL: URL?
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

    static var currentVersion: String {
        (Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String) ?? "0.2.0"
    }

    static func checkForUpdates() async -> State {
        guard let url = URL(string: "https://api.github.com/repos/\(repo)/releases/latest") else {
            return .failed("Invalid release URL")
        }
        var req = URLRequest(url: url, timeoutInterval: 10)
        req.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
        req.setValue("fishpr/\(currentVersion)", forHTTPHeaderField: "User-Agent")

        do {
            let (data, resp) = try await URLSession.shared.data(for: req)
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
                let zipAsset = release.assets.first { $0.name.lowercased().hasSuffix(".zip") }
                    .flatMap { URL(string: $0.browser_download_url) }
                let info = ReleaseInfo(
                    version: remoteVer,
                    htmlURL: htmlURL,
                    zipAssetURL: zipAsset,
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

    /// Downloads the release zip, replaces the installed `.app`, and relaunches fishpr.
    static func downloadAndInstall(_ release: ReleaseInfo) async throws {
        guard let zipURL = release.zipAssetURL else {
            NSWorkspace.shared.open(release.htmlURL)
            return
        }

        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("fishpr-update-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        let zipPath = tmpDir.appendingPathComponent("fishpr.zip")

        let (downloadedURL, resp) = try await URLSession.shared.download(from: zipURL)
        if let http = resp as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
            throw NSError(domain: "UpdateChecker", code: http.statusCode, userInfo: [
                NSLocalizedDescriptionKey: "Download failed (HTTP \(http.statusCode))"
            ])
        }
        try FileManager.default.moveItem(at: downloadedURL, to: zipPath)

        // Unpack using ditto (preserves macOS bundle metadata and code signatures).
        let extractDir = tmpDir.appendingPathComponent("extracted", isDirectory: true)
        try FileManager.default.createDirectory(at: extractDir, withIntermediateDirectories: true)
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/usr/bin/ditto")
        proc.arguments = ["-xk", zipPath.path, extractDir.path]
        try proc.run()
        proc.waitUntilExit()
        guard proc.terminationStatus == 0 else {
            throw NSError(domain: "UpdateChecker", code: Int(proc.terminationStatus), userInfo: [
                NSLocalizedDescriptionKey: "Couldn't unpack update archive."
            ])
        }

        let candidateApp = extractDir.appendingPathComponent("fishpr.app")
        guard FileManager.default.fileExists(atPath: candidateApp.path) else {
            throw NSError(domain: "UpdateChecker", code: 1, userInfo: [
                NSLocalizedDescriptionKey: "Update archive did not contain fishpr.app."
            ])
        }

        // Determine target install bundle (current bundle if inside .app, else /Applications/fishpr.app).
        let targetApp: URL = Bundle.main.bundleURL.pathExtension == "app"
            ? Bundle.main.bundleURL
            : URL(fileURLWithPath: "/Applications/fishpr.app")

        // Spawn a detached shell script that waits for this PID to exit, swaps the bundle, and relaunches.
        let pid = ProcessInfo.processInfo.processIdentifier
        let script = """
        while kill -0 \(pid) 2>/dev/null; do sleep 0.1; done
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
