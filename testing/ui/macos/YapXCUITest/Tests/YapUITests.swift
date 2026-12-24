import XCTest

/// Uses Yap the way a person does, through XCUITest's real events and accessibility queries. Yap has
/// no control socket here, only its own data directory, so everything is reached by clicking.
@MainActor
final class YapUITests: XCTestCase {
    private var app: XCUIApplication!
    private var dataDir: URL!
    private let history = [
        "2026-01-05_09-00-00": "Do not run --force without 3 backups at 10.30.",
        "2026-01-05_09-01-00": "Let's meet on Wednesday.",
        "2026-01-05_09-02-00": "And then deploy it.",
    ]

    override func setUp() async throws {
        continueAfterFailure = false
        let environment = ProcessInfo.processInfo.environment
        let path = try XCTUnwrap(environment["YAP_APP_PATH"], "run these with run_xcuitest.sh")
        let cloud = try XCTUnwrap(environment["YAP_CLOUD_URL"], "run these with run_xcuitest.sh")

        dataDir = FileManager.default.temporaryDirectory.appendingPathComponent("yap-xcui-\(UUID().uuidString)")
        let folder = dataDir.appendingPathComponent("history")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for (id, text) in history {
            try Data(text.utf8).write(to: folder.appendingPathComponent("\(id).txt"))
        }

        app = XCUIApplication(url: URL(fileURLWithPath: path))
        app.launchEnvironment = [
            "YAP_DATA_DIR": dataDir.path,
            "YAP_UPDATE_API_URL": cloud + "/releases/latest",
        ]
        app.launch()
    }

    override func tearDown() async throws {
        app?.terminate()
        if let dataDir { try? FileManager.default.removeItem(at: dataDir) }
    }

    /// Finds text whether AppKit reports it as a label or as a value.
    private func text(_ string: String) -> XCUIElement {
        app.staticTexts.matching(NSPredicate(format: "label == %@ OR value == %@", string, string)).firstMatch
    }

    private func expect(_ element: XCUIElement, _ what: String, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(element.waitForExistence(timeout: 10), "\(what) isn't there", file: file, line: line)
    }

    /// First launch shows onboarding, whose Settings button leads to the main window.
    private func openMainWindow() {
        let settings = app.buttons["Settings…"].firstMatch
        expect(settings, "onboarding's Settings button")
        settings.click()
        expect(app.windows["Settings"], "the Settings window")
    }

    private func open(tab: String) {
        app.windows.toolbars.buttons[tab].firstMatch.click()
        expect(app.windows[tab], "the \(tab) window")
    }

    func testOnboardingAppearsOnFirstLaunch() {
        expect(app.windows["Welcome to Yap"], "the welcome window")
        expect(text("Microphone"), "the Microphone row")
        expect(text("Accessibility"), "the Accessibility row")
    }

    func testHistorySearchFiltersRows() {
        openMainWindow()
        open(tab: "History")
        for row in history.values { expect(text(row), row) }

        let search = app.windows["History"].textFields.firstMatch
        search.click()
        search.typeText("dply")
        expect(text("And then deploy it."), "the matching row")
        let other = text("Let's meet on Wednesday.")
        let gone = expectation(for: NSPredicate(format: "exists == false"), evaluatedWith: other)
        wait(for: [gone], timeout: 5)
    }

    func testConfirmBeforeDeletingIsSaved() throws {
        openMainWindow()
        let settings = app.windows["Settings"]
        // SwiftUI names a switch in a form only through the text beside it, so its own label is empty.
        let toggle = settings.switches["confirm-before-deleting"].firstMatch
        expect(toggle, "the Confirm before deleting switch")
        // It starts below the fold, where a click can't reach it.
        for _ in 0..<5 where !toggle.isHittable {
            settings.scrollViews.firstMatch.scroll(byDeltaX: 0, deltaY: -100)
        }
        toggle.click()

        let file = dataDir.appendingPathComponent("config.json")
        let saved = expectation(for: NSPredicate { _, _ in
            guard let data = try? Data(contentsOf: file),
                  let config = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
            else { return false }
            return config["confirmDelete"] as? Bool == false
        }, evaluatedWith: nil)
        wait(for: [saved], timeout: 5)
        expect(app.buttons["Refresh microphones"].firstMatch, "the microphone refresh button")
    }

    func testModelsAndAboutTabs() {
        openMainWindow()
        open(tab: "Models")
        // Each row is one button whose label starts with the model's name. Don't use CONTAINS on `value`:
        // a scroll bar's value is a number, so the predicate throws, and that query hung for two minutes.
        let model = app.windows["Models"].buttons
            .matching(NSPredicate(format: "label CONTAINS %@", "Parakeet Ultra")).firstMatch
        expect(model, "Parakeet Ultra")
        open(tab: "About")
        app.buttons["Check for Updates"].firstMatch.click()
        expect(text("You're up to date"), "the update result from the mock server")
    }
}
