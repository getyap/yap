import AppKit
import YapCore
import Foundation

/// Why the HUD pill is offering a retry.
enum HudFailure: Equatable {
    case error
    case noSpeech
    case cancelled
}

/// Floating, non-activating macOS HUD overlay modeled pixel-for-pixel after Wispr Flow's
/// bottom Flow Bar pill and copy card (with the Yap logo).
@MainActor
final class HudController {
    /// Created for the first dictation or notice, so an idle Yap has no HUD window.
    private lazy var panel = makePanel()
    private lazy var view = HudCanvasView(logoProvider: logoProvider)
    private let logoProvider: @MainActor () -> NSImage?
    private var timer: Timer?
    private let onEvent: (YapEvent) -> Void
    private let onVisibilityChanged: (Bool) -> Void
    private var lastReportedVisible = false
    var isVisible: Bool { lastReportedVisible }

    init(
        logoProvider: @escaping @MainActor () -> NSImage?,
        onEvent: @escaping (YapEvent) -> Void,
        onVisibilityChanged: @escaping (Bool) -> Void
    ) {
        self.logoProvider = logoProvider
        self.onEvent = onEvent
        self.onVisibilityChanged = onVisibilityChanged
    }

    private func makePanel() -> NSPanel {
        let panel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 420, height: 220),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: true
        )
        panel.level = .statusBar
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.ignoresMouseEvents = true
        panel.hidesOnDeactivate = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        panel.isMovable = false
        if TestSeams.isInvisible { panel.alphaValue = 0 }

        panel.contentView = view

        view.onCancel = { [weak self] in
            self?.onEvent(.dismiss)
        }
        view.onStop = { [weak self] in
            self?.onEvent(.stop)
        }
        view.onRetry = { [weak self] in
            self?.onEvent(.retry)
            self?.busy()
        }
        view.onCopy = { [weak self] in
            self?.onEvent(.copyLast)
        }
        view.onHideFinished = { [weak self] in
            self?.finishHide()
        }
        view.onStandstill = { [weak self] in
            self?.stopRunning()
        }
        view.onInteractivityChanged = { [weak self] interactive in
            self?.panel.ignoresMouseEvents = !interactive || TestSeams.isInvisible
        }
        view.onDesiredSizeChanged = { [weak self] size in
            self?.positionPanel(size: size)
        }
        return panel
    }

    func show(isToggleMode: Bool = false) {
        ensureRunning()
        view.setRecording(isToggleMode: isToggleMode)
        positionPanel(size: view.desiredSurfaceSize)
        panel.orderFrontRegardless()
        reportVisible(true)
    }

    func busy() {
        ensureRunning()
        view.setMode(.busy)
        positionPanel(size: view.desiredSurfaceSize)
        panel.orderFrontRegardless()
        reportVisible(true)
    }

    func fail(_ why: HudFailure) {
        ensureRunning()
        view.setFailure(why)
        positionPanel(size: view.desiredSurfaceSize)
        panel.orderFrontRegardless()
        reportVisible(true)
    }

    func offer(_ text: String) {
        ensureRunning()
        view.setOffer(text)
        positionPanel(size: view.desiredSurfaceSize)
        panel.orderFrontRegardless()
        reportVisible(true)
    }

    func showNotice(_ text: String, icon: String = "mic.fill") {
        ensureRunning()
        view.setNotice(text, icon: icon)
        positionPanel(size: view.desiredSurfaceSize)
        panel.orderFrontRegardless()
        reportVisible(true)
    }

    func hide() {
        guard isVisible else { return }
        ensureRunning()
        view.beginHide()
        reportVisible(false)
    }

    func setLevel(_ level: Float) {
        view.targetLevel = CGFloat(level)
    }

    /// Where the bars read the microphone's loudness from, once per frame, until recording ends.
    var levelSource: (() -> Float)? {
        get { view.levelSource }
        set { view.levelSource = newValue }
    }

    func snapshotPNG(to url: URL) {
        view.settleForSnapshot()
        view.layoutSubtreeIfNeeded()
        let bounds = view.bounds
        guard bounds.width > 0, bounds.height > 0,
              let rep = view.bitmapImageRepForCachingDisplay(in: bounds)
        else { return }
        view.cacheDisplay(in: bounds, to: rep)
        if let png = rep.representation(using: .png, properties: [:]) {
            try? png.write(to: url)
        }
    }

    /// Microseconds that each of `count` recording frames takes this process: updating the meter, drawing
    /// what changed and sending it to the window server. For the test suites' benchmark.
    func timeFrames(_ count: Int) -> [Double] {
        show(isToggleMode: true)
        defer { hide() }
        view.settleForSnapshot()
        view.tick()
        view.displayIfNeeded()
        CATransaction.flush()
        return (0..<count).map { frame in
            view.targetLevel = CGFloat(frame % 10) / 10
            let start = DispatchTime.now().uptimeNanoseconds
            view.tick()
            view.displayIfNeeded()
            CATransaction.flush()
            return Double(DispatchTime.now().uptimeNanoseconds - start) / 1_000
        }
    }

    private func ensureRunning() {
        guard timer == nil else { return }
        view.willRun()
        let t = Timer(timeInterval: 1.0 / 60.0, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.view.tick() }
        }
        RunLoop.main.add(t, forMode: .common)
        timer = t
    }

    private func stopRunning() {
        timer?.invalidate()
        timer = nil
    }

    private func finishHide() {
        stopRunning()
        panel.orderOut(nil)
        panel.ignoresMouseEvents = true
        view.releaseContents()
        reportVisible(false)
    }

    private func reportVisible(_ visible: Bool) {
        guard visible != lastReportedVisible else { return }
        lastReportedVisible = visible
        onVisibilityChanged(visible)
    }

    private func positionPanel(size: CGSize) {
        let mouse = NSEvent.mouseLocation
        let screen = NSScreen.screens.first { NSMouseInRect(mouse, $0.frame, false) } ?? NSScreen.main ?? NSScreen.screens.first
        guard let screen else { return }
        // Anchor cleanly just above the Dock / visible bottom edge (matching Wispr Flow's bottom bar).
        let visibleBottom = screen.visibleFrame.minY
        let bottomInset: CGFloat = 14 - HudCanvasView.shadowPad
        let x = round(screen.frame.midX - size.width / 2.0)
        let y = round(visibleBottom + bottomInset)
        let rect = NSRect(x: x, y: y, width: size.width, height: size.height)
        if panel.frame != rect {
            panel.setFrame(rect, display: false)
            view.frame = NSRect(origin: .zero, size: size)
        }
    }
}

// MARK: - CoreGraphics Canvas View (exact Wispr Flow geometry, colors, typography & animations)

private final class HudCanvasView: NSView {
    enum Mode: Equatable {
        case recording
        case busy
        case failed
        case offer
        case notice
    }

    enum Phase: Equatable {
        case hidden
        case entering
        case shown
        case leaving
    }

    enum ButtonKind: Equatable {
        case cancel
        case stop
        case retry
        case close
        case copy
    }

    // Room around pill/card for drop shadow and entrance lift.
    static let shadowPad: CGFloat = 20

    // Exact Wispr Flow pill geometry (bottom bar)
    private static let pillH: CGFloat = 30
    private static let pttWidth: CGFloat = 73        // activePtt
    private static let popoWidth: CGFloat = 102.5    // activePopo (cancel + bars + stop)
    private static let loadingWidth: CGFloat = 84    // dictationLoading (dimmed bars + 14pt conic spinner)
    private static let errorBarsWidth: CGFloat = 91  // error pill with bars + retry
    private static let popoBtnSize: CGFloat = 18     // 18x18 circle cancel/stop/retry buttons
    private static let popoRowGap: CGFloat = 4
    private static let spinnerSize: CGFloat = 14     // 14x14 conic-gradient spinner
    private static let spinnerSlotW: CGFloat = 22

    // Exact Wispr Flow waveform bars: 10 bars, 2pt wide, 2pt gap (38pt total)
    fileprivate static let barsCount = 10
    fileprivate static let barW: CGFloat = 2
    fileprivate static let barGap: CGFloat = 2
    fileprivate static let barsW: CGFloat = CGFloat(barsCount) * barW + CGFloat(barsCount - 1) * barGap // 38pt
    private static let barMinH: CGFloat = 2
    private static let barMaxH: CGFloat = 16
    fileprivate static let barRadius: CGFloat = 0.75
    private static let barDelays: [CGFloat] = [0, 1, 2, 3, 4, -5, -4, -3, -2, -1].map { $0 * 0.1 }

    // Wispr Flow color palette tokens
    private static let colShadeBlack = CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 1)
    private static let colVast900 = CGColor(srgbRed: 0x30 / 255.0, green: 0x30 / 255.0, blue: 0x2F / 255.0, alpha: 1)
    private static let colVast700 = CGColor(srgbRed: 0x5B / 255.0, green: 0x5B / 255.0, blue: 0x59 / 255.0, alpha: 1)
    private static let colVast600 = CGColor(srgbRed: 0x71 / 255.0, green: 0x71 / 255.0, blue: 0x6E / 255.0, alpha: 1)
    private static let colVast300 = NSColor(srgbRed: 0xB3 / 255.0, green: 0xB2 / 255.0, blue: 0xAD / 255.0, alpha: 1)
    private static let colSand50 = NSColor(srgbRed: 0xFC / 255.0, green: 0xFC / 255.0, blue: 0xFB / 255.0, alpha: 1)
    private static let colSand50CG = CGColor(srgbRed: 0xFC / 255.0, green: 0xFC / 255.0, blue: 0xFB / 255.0, alpha: 1)
    private static let colSand600 = NSColor(srgbRed: 0xEE / 255.0, green: 0xEB / 255.0, blue: 0xE3 / 255.0, alpha: 1)
    private static let colSand950CG = CGColor(srgbRed: 0x4D / 255.0, green: 0x4A / 255.0, blue: 0x42 / 255.0, alpha: 1)
    private static let colDestructive500 = CGColor(srgbRed: 0xEE / 255.0, green: 0x6A / 255.0, blue: 0x6A / 255.0, alpha: 1)
    private static let colVast950CG = CGColor(srgbRed: 0x1A / 255.0, green: 0x1A / 255.0, blue: 0x1A / 255.0, alpha: 1)

    // Exact Wispr Flow Copy Card (module 27937) & Mini Notice Pill (variant: "mini", MicSwitched)
    private static let cardW: CGFloat = 380
    private static let cardPad: CGFloat = 16
    private static let cardRadius: CGFloat = 24
    private static let cardLogoSize: CGFloat = 16
    private static let cardCloseSize: CGFloat = 24
    private static let cardHeaderH: CGFloat = 20
    private static let cardLineH: CGFloat = 20
    private static let cardMaxLines = 3
    private static let cardCopyH: CGFloat = 32
    private static let cardCopyPadX: CGFloat = 12
    private static let cardCopyIcon: CGFloat = 13
    private static let cardCopyGap: CGFloat = 6

    private static let noticeH: CGFloat = 44        // 12px top + 20px line + 12px bottom
    private static let noticeRadius: CGFloat = 20   // ik.mini = 20
    private static let noticePadX: CGFloat = 16
    private static let noticeMaxW: CGFloat = 440
    private static let noticeGap: CGFloat = 8
    private static let noticeSecs: CGFloat = 2.8

    // Exact Wispr Flow typography
    private static let pillLabelFont = NSFont.systemFont(ofSize: 12, weight: .medium)
    private static let cardHintFont = NSFont.systemFont(ofSize: 12, weight: .regular)
    private static let cardBodyFont = NSFont.systemFont(ofSize: 14, weight: .regular)
    private static let cardCopyFont = NSFont.systemFont(ofSize: 14, weight: .semibold)
    private static let noticeFont = NSFont.systemFont(ofSize: 14, weight: .regular)

    private static let copySymbol: NSImage? = makeButtonSymbol("doc.on.doc", pointSize: 12.5, color: colSand600)
    private static let copiedSymbol: NSImage? = makeButtonSymbol("checkmark", pointSize: 12.5, color: colSand600)

    private static func makeButtonSymbol(_ name: String, pointSize: CGFloat, color: NSColor) -> NSImage? {
        guard let base = NSImage(systemSymbolName: name, accessibilityDescription: nil) else { return nil }
        let config = NSImage.SymbolConfiguration(pointSize: pointSize, weight: .semibold)
            .applying(NSImage.SymbolConfiguration(paletteColors: [color]))
        return base.withSymbolConfiguration(config)
    }

    // Timing constants
    private static let enterSecs: CGFloat = 0.20
    private static let leaveSecs: CGFloat = 0.14
    private static let retrySecs: CGFloat = 10.0
    private static let cancelledSecs: CGFloat = 3.0
    private static let offerSecs: CGFloat = 10.0
    private static let copiedSecs: CGFloat = 0.7
    private static let morphRate: CGFloat = 18.0
    private static let meterAttack: CGFloat = 32.0
    private static let meterRelease: CGFloat = 9.0

    var onCancel: (() -> Void)?
    var onStop: (() -> Void)?
    var onRetry: (() -> Void)?
    var onCopy: (() -> Void)?
    var onHideFinished: (() -> Void)?
    /// Nothing will change until the next call, so frames can stop.
    var onStandstill: (() -> Void)?
    var onInteractivityChanged: ((Bool) -> Void)?
    var onDesiredSizeChanged: ((CGSize) -> Void)?

    var targetLevel: CGFloat = 0
    var levelSource: (() -> Float)?

    /// What moves while the pill itself doesn't, on top of a picture of the pill that stays as it is.
    /// Redrawing the pill 60 times a second, blurred shadow and all, was nearly all of the HUD's work.
    private let bars = HudBarsLayer()
    private let spinner = HudSpinnerLayer()
    /// Which of them is showing. `draw` leaves that part out.
    private var overlay = Overlay.none

    private enum Overlay {
        case none
        case bars
        case spinner
    }

    private let logoProvider: @MainActor () -> NSImage?
    private var logo: NSImage? { logoProvider() }
    private var mode: Mode = .recording
    private var isToggleRecording = false
    private var phase: Phase = .hidden
    private var failure: HudFailure = .error

    private var started = CFAbsoluteTimeGetCurrent()
    private var since = CFAbsoluteTimeGetCurrent()
    private var lastFrame = CFAbsoluteTimeGetCurrent()

    private var level: CGFloat = 0
    private var frozenBarHeights: [CGFloat]?
    private var popoMix: CGFloat = 0
    private var busyMix: CGFloat = 0
    private var failedMix: CGFloat = 0
    private var labelledMix: CGFloat = 0
    private var growMix: CGFloat = 0

    private var countdown: CGFloat = retrySecs
    private var limit: CGFloat = retrySecs
    private var copiedAt: CFAbsoluteTime?
    private var hovered = false
    private var hoveredButton: ButtonKind?
    private var trackingArea: NSTrackingArea?

    private var cardLines: [String] = []
    private var cardHeight: CGFloat = 136
    private var noticeText: String = ""
    private var noticeSymbol: NSImage?
    private var noticeWidth: CGFloat = 180

    override var isFlipped: Bool { true }

    init(logoProvider: @escaping @MainActor () -> NSImage?) {
        self.logoProvider = logoProvider
        super.init(frame: .zero)
        wantsLayer = true
        for moving in [bars, spinner] {
            moving.isHidden = true
            layer?.addSublayer(moving)
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let existing = trackingArea {
            removeTrackingArea(existing)
        }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .mouseMoved, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        trackingArea = area
    }

    var desiredSurfaceSize: CGSize {
        if mode == .offer {
            return CGSize(width: ceil(Self.cardW + 2 * Self.shadowPad), height: ceil(cardHeight + 2 * Self.shadowPad))
        }
        if mode == .notice {
            return CGSize(width: ceil(noticeWidth + 2 * Self.shadowPad), height: ceil(Self.noticeH + 2 * Self.shadowPad))
        }
        let labelW = max(
            Self.textWidth("No speech detected", font: Self.pillLabelFont),
            Self.textWidth("Cancelled", font: Self.pillLabelFont)
        )
        let failedLabelPillW = 14 + labelW + 8 + Self.popoBtnSize + 6
        let maxW = max(Self.popoWidth, max(Self.loadingWidth, failedLabelPillW))
        return CGSize(width: ceil(maxW + 2 * Self.shadowPad), height: ceil(Self.pillH + 2 * Self.shadowPad))
    }

    func setRecording(isToggleMode: Bool) {
        self.isToggleRecording = isToggleMode
        self.frozenBarHeights = nil
        setMode(.recording)
    }

    func setMode(_ newMode: Mode) {
        let wasHidden = (phase == .hidden)
        let wasOffer = (mode == .offer)
        let wasNotice = (mode == .notice)
        let wasRecording = (mode == .recording)

        if wasRecording && newMode == .busy {
            // Freeze current bar heights like Wispr Flow's `frozenBarTransforms`
            let time = CGFloat(CFAbsoluteTimeGetCurrent() - started)
            frozenBarHeights = (0..<Self.barsCount).map { currentBarHeight(index: $0, time: time, audioLevel: level) }
        } else if newMode != .busy {
            frozenBarHeights = nil
        }

        if newMode != mode { show(.none) } // The panel can change size before the next frame.
        mode = newMode
        copiedAt = nil

        switch newMode {
        case .failed:
            limit = (failure == .cancelled) ? Self.cancelledSecs : Self.retrySecs
        case .offer:
            limit = Self.offerSecs
        case .notice:
            limit = Self.noticeSecs
        case .recording, .busy:
            break
        }
        countdown = limit

        let now = CFAbsoluteTimeGetCurrent()
        if wasHidden || (wasOffer && newMode != .offer) || (wasNotice != (newMode == .notice)) {
            phase = .entering
            since = now
            started = now
            lastFrame = now
            hovered = false
            hoveredButton = nil
            level = 0
            targetLevel = 0
            popoMix = (newMode == .recording && isToggleRecording) ? 1 : 0
            busyMix = (newMode == .busy) ? 1 : 0
            failedMix = (newMode == .failed) ? 1 : 0
            labelledMix = showingLabel ? 1 : 0
            growMix = (newMode == .offer) ? 1 : 0
        } else if phase == .leaving {
            phase = .entering
            since = now
        }

        let interactive = (newMode == .failed || newMode == .offer || (newMode == .recording && isToggleRecording)) && phase != .leaving
        onInteractivityChanged?(interactive)
        onDesiredSizeChanged?(desiredSurfaceSize)
        needsDisplay = true
    }

    func setFailure(_ why: HudFailure) {
        failure = why
        setMode(.failed)
    }

    func setOffer(_ text: String) {
        cardLines = Self.wrapText(text, font: Self.cardBodyFont, maxWidth: Self.cardW - 2 * Self.cardPad, maxLines: Self.cardMaxLines)
        // Exact Wispr Flow vertical rhythm: top 16 + header 20 + gap 10 + body lines*20 + gap 14 + copyBtn 32 + bottom 16
        cardHeight = Self.cardPad + Self.cardHeaderH + 10 + Self.cardLineH * CGFloat(max(1, cardLines.count)) + 14 + Self.cardCopyH + Self.cardPad
        setMode(.offer)
    }

    func setNotice(_ text: String, icon: String = "mic.fill") {
        let sym = Self.makeButtonSymbol(icon, pointSize: 13.5, color: Self.colSand50)
        noticeSymbol = sym
        let iconW = sym?.size.width ?? 0
        let maxTextW = Self.noticeMaxW - 2 * Self.noticePadX - (iconW > 0 ? iconW + Self.noticeGap : 0)
        noticeText = Self.truncateSingleLine(text, font: Self.noticeFont, maxWidth: maxTextW)
        let textW = Self.textWidth(noticeText, font: Self.noticeFont)
        noticeWidth = min(Self.noticeMaxW, ceil(2 * Self.noticePadX + (iconW > 0 ? iconW + Self.noticeGap : 0) + textW))
        setMode(.notice)
    }

    func settleForSnapshot() {
        phase = .shown
        level = targetLevel
        popoMix = (mode == .recording && isToggleRecording) ? 1 : 0
        busyMix = (mode == .busy) ? 1 : 0
        failedMix = (mode == .failed) ? 1 : 0
        labelledMix = showingLabel ? 1 : 0
        growMix = (mode == .offer) ? 1 : 0
        if mode == .busy && frozenBarHeights == nil {
            frozenBarHeights = (0..<Self.barsCount).map { currentBarHeight(index: $0, time: 0.35, audioLevel: 0.45) }
        }
        show(.none)
        needsDisplay = true
    }

    /// The window is off screen: nothing needs its pictures until it's shown again, which draws them anew.
    func releaseContents() {
        show(.none)
        layer?.contents = nil
        levelSource = nil
    }

    /// Hands the moving part of a settled pill to its own layer, or takes it back for a transition.
    private func show(_ next: Overlay) {
        guard next != overlay else { return }
        overlay = next
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        bars.isHidden = next != .bars
        spinner.isHidden = next != .spinner
        CATransaction.commit()
        if next == .spinner {
            let radius = Self.spinnerSize / 2
            let x = bounds.width / 2 + Self.loadingWidth / 2 - 14 - radius + 4
            spinner.spin(around: CGPoint(x: x, y: pillMidY), turned: CGFloat(CFAbsoluteTimeGetCurrent() - started), scale: layer?.contentsScale ?? 2) {
                self.drawConicSpinner(ctx: $0, center: $1, radius: radius - 1, lineWidth: 2, angle: 0, alpha: 1)
            }
        } else {
            spinner.stop()
        }
        needsDisplay = true
    }

    private var pillMidY: CGFloat { bounds.height - Self.shadowPad - Self.pillH / 2 }

    /// Whether every blend between two looks has reached its end, so the pill is standing still.
    private func isSettled(popo: CGFloat, busy: CGFloat) -> Bool {
        func at(_ value: CGFloat, _ target: CGFloat) -> Bool { abs(value - target) < 0.001 }
        return phase == .shown && at(popoMix, popo) && at(busyMix, busy) && at(failedMix, 0) && at(labelledMix, 0) && at(growMix, 0)
    }

    func beginHide() {
        guard phase != .hidden && phase != .leaving else { return }
        phase = .leaving
        since = CFAbsoluteTimeGetCurrent()
        hovered = false
        hoveredButton = nil
        onInteractivityChanged?(false)
        NSCursor.arrow.set()
    }

    /// Frames are about to start. Time spent without them mustn't count as one long frame.
    func willRun() {
        lastFrame = CFAbsoluteTimeGetCurrent()
    }

    func tick() {
        guard phase != .hidden else { return }
        if let levelSource, mode == .recording { targetLevel = CGFloat(levelSource()) }
        let now = CFAbsoluteTimeGetCurrent()
        let dt = min(0.1, max(0.001, CGFloat(now - lastFrame)))
        lastFrame = now

        if (mode == .failed || mode == .offer || mode == .notice) && phase != .leaving && !hovered {
            countdown -= dt
            if countdown <= 0 {
                beginHide()
            }
        }
        if mode == .offer && phase != .leaving, let copiedAt, CGFloat(now - copiedAt) >= Self.copiedSecs {
            beginHide()
        }

        let prevPopo = popoMix
        let prevBusy = busyMix
        let prevFailed = failedMix
        let prevLabelled = labelledMix
        let prevGrow = growMix

        let effTarget = (mode == .recording) ? targetLevel : 0
        let rate = (effTarget > level) ? Self.meterAttack : Self.meterRelease
        level += (effTarget - level) * min(1, rate * dt)

        let morph = min(1, Self.morphRate * dt)
        let targetPopo: CGFloat = (mode == .recording && isToggleRecording) ? 1 : 0
        popoMix += (targetPopo - popoMix) * morph
        busyMix += ((mode == .busy ? 1 : 0) - busyMix) * morph
        failedMix += ((mode == .failed ? 1 : 0) - failedMix) * morph
        labelledMix += ((showingLabel ? 1 : 0) - labelledMix) * morph
        growMix += ((mode == .offer ? 1 : 0) - growMix) * morph

        if phase == .leaving && CGFloat(now - since) >= Self.leaveSecs {
            phase = .hidden
            onHideFinished?()
            return
        }

        if mode == .recording, isSettled(popo: targetPopo, busy: 0) {
            show(.bars)
            popoMix = targetPopo
            let time = CGFloat(now - started)
            bars.update(alpha: level > 0.06 ? 1 : 0.42, midX: bounds.width / 2, midY: pillMidY) {
                currentBarHeight(index: $0, time: time, audioLevel: level)
            }
            return
        }
        if mode == .busy, isSettled(popo: 0, busy: 1) {
            show(.spinner) // Turns by itself, in the window server.
            onStandstill?()
            return
        }
        show(.none)

        // Skip redundant 60 FPS CoreGraphics redraws once a static notice (or hovered offer card) has settled.
        let isStaticMode = phase == .shown && (mode == .notice || (mode == .offer && hovered))
        if isStaticMode {
            let morphed = abs(popoMix - prevPopo) > 0.001
                || abs(busyMix - prevBusy) > 0.001
                || abs(failedMix - prevFailed) > 0.001
                || abs(labelledMix - prevLabelled) > 0.001
                || abs(growMix - prevGrow) > 0.001
            if morphed {
                needsDisplay = true
            }
        } else {
            needsDisplay = true
        }
    }

    // MARK: - Pointer Handling

    override func mouseEntered(with event: NSEvent) {
        updateHover(at: convert(event.locationInWindow, from: nil))
    }

    override func mouseMoved(with event: NSEvent) {
        updateHover(at: convert(event.locationInWindow, from: nil))
    }

    override func mouseExited(with event: NSEvent) {
        hovered = false
        hoveredButton = nil
        NSCursor.arrow.set()
        needsDisplay = true
    }

    override func mouseDown(with event: NSEvent) {
        guard phase != .leaving else { return }
        let pt = convert(event.locationInWindow, from: nil)
        updateHover(at: pt)
        switch (mode, hoveredButton) {
        case (.recording, .cancel):
            onCancel?()
        case (.recording, .stop):
            onStop?()
        case (.failed, .retry):
            onRetry?()
        case (.offer, .close):
            beginHide()
        case (.offer, .copy) where copiedAt == nil:
            copiedAt = CFAbsoluteTimeGetCurrent()
            onCopy?()
            needsDisplay = true
        default:
            break
        }
    }

    private func updateHover(at pt: CGPoint) {
        guard phase != .leaving else { return }
        var isInside = false
        var btn: ButtonKind?

        if mode == .recording && isToggleRecording {
            let pw = Self.popoWidth
            let left = (bounds.width - pw) / 2
            let top = bounds.height - Self.shadowPad - Self.pillH
            let pillRect = CGRect(x: left, y: top, width: pw, height: Self.pillH)
            isInside = pillRect.contains(pt)
            let cy = top + Self.pillH / 2
            let inset: CGFloat = 6 + Self.popoBtnSize / 2
            if hypot(pt.x - (left + inset), pt.y - cy) <= Self.popoBtnSize / 2 + 2 {
                btn = .cancel
            } else if hypot(pt.x - (left + pw - inset), pt.y - cy) <= Self.popoBtnSize / 2 + 2 {
                btn = .stop
            }
        } else if mode == .failed {
            let (left, pw, center) = failedLayout()
            let pillRect = CGRect(x: left, y: bounds.height - Self.shadowPad - Self.pillH, width: pw, height: Self.pillH)
            isInside = pillRect.contains(pt)
            if hypot(pt.x - center.x, pt.y - center.y) <= Self.popoBtnSize / 2 + 3 {
                btn = .retry
            }
        } else if mode == .offer {
            let origin = cardOrigin()
            let rect = CGRect(x: origin.x, y: origin.y, width: Self.cardW, height: cardHeight)
            isInside = rect.contains(pt)
            if isInside {
                let lx = pt.x - origin.x
                let ly = pt.y - origin.y
                let closeCenter = CGPoint(x: Self.cardW - 12 - Self.cardCloseSize / 2, y: 12 + Self.cardCloseSize / 2)
                if hypot(lx - closeCenter.x, ly - closeCenter.y) <= Self.cardCloseSize / 2 + 2 {
                    btn = .close
                } else if copyButtonRect().contains(CGPoint(x: lx, y: ly)) {
                    btn = .copy
                }
            }
        }

        hovered = isInside
        if btn != hoveredButton {
            hoveredButton = btn
            if btn != nil {
                NSCursor.pointingHand.set()
            } else {
                NSCursor.arrow.set()
            }
            needsDisplay = true
        }
    }

    // MARK: - Drawing

    override func draw(_ dirtyRect: NSRect) {
        guard phase != .hidden, let ctx = NSGraphicsContext.current?.cgContext else { return }

        let now = CFAbsoluteTimeGetCurrent()
        let time = CGFloat(now - started)
        let elapsed = CGFloat(now - since)

        let scale: CGFloat
        let drop: CGFloat
        let opacity: CGFloat
        switch phase {
        case .entering:
            let p = min(1, elapsed / Self.enterSecs)
            if p >= 1 { phase = .shown }
            let e = Self.wisprEaseOut(p)
            scale = 0.88 + 0.12 * e
            drop = 6 * (1 - e)
            opacity = min(1, p * 2.5)
        case .shown:
            scale = 1; drop = 0; opacity = 1
        case .leaving:
            let p = min(1, elapsed / Self.leaveSecs)
            scale = 1 - 0.08 * p
            drop = 4 * p
            opacity = 1 - p
        case .hidden:
            return
        }

        ctx.saveGState()
        ctx.setAlpha(max(0, min(1, opacity)))

        let leftFraction = max(0, min(1, countdown / max(0.01, limit)))
        if mode == .notice {
            drawNotice(ctx: ctx, scale: scale, drop: drop)
        } else {
            if growMix > 0.001 {
                drawCard(ctx: ctx, scale: scale, drop: drop, left: leftFraction)
            }
            drawPill(ctx: ctx, time: time, scale: scale, drop: drop, left: leftFraction)
        }
        ctx.restoreGState()
    }

    private func currentPillWidth() -> CGFloat {
        let baseRec = Self.pttWidth + (Self.popoWidth - Self.pttWidth) * popoMix
        let busyW = Self.loadingWidth
        let failW: CGFloat
        if let txt = failureLabelText {
            failW = 14 + Self.textWidth(txt, font: Self.pillLabelFont) + 8 + Self.popoBtnSize + 6
        } else {
            failW = Self.errorBarsWidth
        }
        var w = baseRec
        w += (busyW - w) * busyMix
        w += (failW - w) * failedMix
        return w
    }

    private func drawPill(ctx: CGContext, time: CGFloat, scale: CGFloat, drop: CGFloat, left: CGFloat) {
        let fade = max(0, min(1, 1 - 4 * growMix))
        guard fade > 0.01 else { return }

        let pw = currentPillWidth()
        let cy = Self.pillH / 2

        ctx.saveGState()
        ctx.translateBy(x: bounds.width / 2, y: bounds.height - Self.shadowPad - cy + drop)
        ctx.scaleBy(x: scale, y: scale)
        ctx.translateBy(x: -pw / 2, y: -cy)

        if growMix < 0.001 {
            let border = (failure == .error && failedMix > 0.2) ? Self.colDestructive500 : Self.colVast900
            drawPillBody(ctx: ctx, w: pw, h: Self.pillH, r: Self.pillH / 2, borderColor: border, shadowBlur: 12, shadowY: 2, shadowAlpha: 0.42)
        }

        // Toggle-mode left Cancel (×) and right Stop (■) circular buttons (Wispr Flow activePopo)
        let btnAlpha = popoMix * (1 - busyMix) * (1 - failedMix) * fade
        if btnAlpha > 0.01 {
            let r = (Self.popoBtnSize / 2) * btnAlpha
            let inset: CGFloat = 6 + Self.popoBtnSize / 2

            // Left Cancel button (#4d4a42 circle + #fcfcfb ×)
            let cx = inset
            ctx.setFillColor(Self.colSand950CG.copy(alpha: (hoveredButton == .cancel ? 1.0 : 0.9) * btnAlpha)!)
            ctx.addArc(center: CGPoint(x: cx, y: cy), radius: r, startAngle: 0, endAngle: .pi * 2, clockwise: false)
            ctx.fillPath()

            let arm: CGFloat = 3.2 * btnAlpha
            ctx.setLineCap(.round)
            ctx.setLineWidth(1.6)
            ctx.setStrokeColor(Self.colSand50CG.copy(alpha: btnAlpha)!)
            ctx.move(to: CGPoint(x: cx - arm, y: cy - arm))
            ctx.addLine(to: CGPoint(x: cx + arm, y: cy + arm))
            ctx.move(to: CGPoint(x: cx + arm, y: cy - arm))
            ctx.addLine(to: CGPoint(x: cx - arm, y: cy + arm))
            ctx.strokePath()

            // Right Stop button (#fcfcfb circle + #1a1a1a rounded square)
            let sx = pw - inset
            ctx.setFillColor(Self.colSand50CG.copy(alpha: (hoveredButton == .stop ? 0.88 : 1.0) * btnAlpha)!)
            ctx.addArc(center: CGPoint(x: sx, y: cy), radius: r, startAngle: 0, endAngle: .pi * 2, clockwise: false)
            ctx.fillPath()

            let sq: CGFloat = 6 * btnAlpha
            let sqRect = CGRect(x: sx - sq / 2, y: cy - sq / 2, width: sq, height: sq)
            ctx.setFillColor(Self.colVast950CG.copy(alpha: btnAlpha)!)
            ctx.addPath(CGPath(roundedRect: sqRect, cornerWidth: 1.5, cornerHeight: 1.5, transform: nil))
            ctx.fillPath()
        }

        // Waveform bars (10 thin 2pt bars, 2pt gap)
        let barsAlpha = (1 - labelledMix) * fade
        if barsAlpha > 0.01, overlay != .bars {
            // Center bars when recording; shift slightly left when spinner or retry occupies right slot
            let rightSlotOffset = (Self.spinnerSlotW * 0.5) * max(busyMix, failedMix)
            let barsStartX = (pw - Self.barsW) / 2 - rightSlotOffset

            // Wispr Flow color: hsla(0,0%,100%,.4) when silent/dimmed, #fff when micActive, red on error
            let isMicActive = level > 0.06
            let baseWhiteAlpha: CGFloat = isMicActive ? 1.0 : 0.42
            let dimmedAlpha: CGFloat = baseWhiteAlpha + (0.40 - baseWhiteAlpha) * busyMix
            let r: CGFloat = 1.0 + (0xEE / 255.0 - 1.0) * failedMix
            let g: CGFloat = 1.0 + (0x6A / 255.0 - 1.0) * failedMix
            let b: CGFloat = 1.0 + (0x6A / 255.0 - 1.0) * failedMix
            let a = (dimmedAlpha + (0.90 - dimmedAlpha) * failedMix) * barsAlpha
            ctx.setFillColor(CGColor(srgbRed: r, green: g, blue: b, alpha: min(1, a)))

            for i in 0..<Self.barsCount {
                let h: CGFloat
                if let frozen = frozenBarHeights, busyMix > 0.05 {
                    h = frozen[i]
                } else if failedMix > 0.5 {
                    h = Self.barMinH + 2.0
                } else {
                    h = currentBarHeight(index: i, time: time, audioLevel: level)
                }
                let x = barsStartX + CGFloat(i) * (Self.barW + Self.barGap)
                let rect = CGRect(x: x, y: cy - h / 2, width: Self.barW, height: h)
                ctx.addPath(CGPath(roundedRect: rect, cornerWidth: Self.barRadius, cornerHeight: Self.barRadius, transform: nil))
                ctx.fillPath()
            }
        }

        // Failure label ("No speech detected" / "Cancelled") — sleek 12pt medium
        if labelledMix > 0.01, let text = failureLabelText {
            drawText(
                text,
                font: Self.pillLabelFont,
                color: Self.colSand50.withAlphaComponent(0.92 * labelledMix * fade),
                at: CGPoint(x: 14, y: cy)
            )
        }

        // Wispr Flow Conic-Gradient Sweep Spinner (14pt diameter, 2pt stroke, transparent->white)
        let spinAlpha = busyMix * fade
        if spinAlpha > 0.01, overlay != .spinner {
            let sx = pw - 14 - Self.spinnerSize / 2 + 4
            drawConicSpinner(ctx: ctx, center: CGPoint(x: sx, y: cy), radius: Self.spinnerSize / 2 - 1, lineWidth: 2.0, angle: time * .pi * 2, alpha: spinAlpha)
        }

        // Retry button with countdown ring (18pt circle on right)
        let failAlpha = failedMix * fade
        if failAlpha > 0.01 {
            let rx = pw - 6 - Self.popoBtnSize / 2
            let btnR = Self.popoBtnSize / 2

            ctx.setFillColor(Self.colSand950CG.copy(alpha: (hoveredButton == .retry ? 1.0 : 0.85) * failAlpha)!)
            ctx.addArc(center: CGPoint(x: rx, y: cy), radius: btnR, startAngle: 0, endAngle: .pi * 2, clockwise: false)
            ctx.fillPath()

            if left > 0.005 {
                ctx.setLineCap(.round)
                ctx.setLineWidth(1.5)
                ctx.setStrokeColor(Self.colSand50CG.copy(alpha: 0.9 * failAlpha)!)
                ctx.addArc(center: CGPoint(x: rx, y: cy), radius: btnR - 0.75, startAngle: -.pi / 2, endAngle: -.pi / 2 + .pi * 2 * left, clockwise: false)
                ctx.strokePath()
            }

            // Refresh arrow icon
            let start: CGFloat = -.pi / 2 + 0.85
            let sweep: CGFloat = .pi * 2 - 1.25
            let arrowR: CGFloat = 4.0
            ctx.setLineCap(.round)
            ctx.setLineWidth(1.35)
            ctx.setStrokeColor(Self.colSand50CG.copy(alpha: failAlpha)!)
            ctx.addArc(center: CGPoint(x: rx, y: cy), radius: arrowR, startAngle: start, endAngle: start + sweep, clockwise: false)
            ctx.strokePath()

            let end = start + sweep
            let tipX = rx + arrowR * cos(end)
            let tipY = cy + arrowR * sin(end)
            let tx = -sin(end), ty = cos(end)
            let nx = cos(end), ny = sin(end)
            ctx.setFillColor(Self.colSand50CG.copy(alpha: failAlpha)!)
            ctx.beginPath()
            ctx.move(to: CGPoint(x: tipX + 2.0 * tx, y: tipY + 2.0 * ty))
            ctx.addLine(to: CGPoint(x: tipX + 2.1 * nx - 0.65 * tx, y: tipY + 2.1 * ny - 0.65 * ty))
            ctx.addLine(to: CGPoint(x: tipX - 2.1 * nx - 0.65 * tx, y: tipY - 2.1 * ny - 0.65 * ty))
            ctx.closePath()
            ctx.fillPath()
        }

        ctx.restoreGState()
    }

    /// Wispr Flow's exact conic-gradient spinner: smooth sweep from transparent (0%..25%) to crisp white (100%).
    private func drawConicSpinner(ctx: CGContext, center: CGPoint, radius: CGFloat, lineWidth: CGFloat, angle: CGFloat, alpha: CGFloat) {
        let segments = 24
        let sweep: CGFloat = .pi * 1.5 // 270 deg (25%..100%)
        let step = sweep / CGFloat(segments)
        ctx.setLineCap(.round)
        ctx.setLineWidth(lineWidth)
        for i in 0..<segments {
            let t = CGFloat(i + 1) / CGFloat(segments)
            let a0 = angle + CGFloat(i) * step
            let a1 = a0 + step + 0.04
            ctx.setStrokeColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: t * t * alpha))
            ctx.addArc(center: center, radius: radius, startAngle: a0, endAngle: a1, clockwise: false)
            ctx.strokePath()
        }
    }

    private func drawNotice(ctx: CGContext, scale: CGFloat, drop: CGFloat) {
        let w = noticeWidth
        let h = Self.noticeH
        ctx.saveGState()
        ctx.translateBy(x: bounds.width / 2, y: bounds.height - Self.shadowPad - h / 2 + drop)
        ctx.scaleBy(x: scale, y: scale)
        ctx.translateBy(x: -w / 2, y: -h / 2)

        drawPillBody(ctx: ctx, w: w, h: h, r: Self.noticeRadius, borderColor: Self.colVast900, shadowBlur: 14, shadowY: 3, shadowAlpha: 0.44)

        var x = Self.noticePadX
        if let sym = noticeSymbol {
            let iconRect = CGRect(x: x, y: (h - sym.size.height) / 2, width: sym.size.width, height: sym.size.height)
            sym.draw(in: iconRect, from: .zero, operation: .sourceOver, fraction: 1.0, respectFlipped: true, hints: nil)
            x += sym.size.width + Self.noticeGap
        }
        drawText(noticeText, font: Self.noticeFont, color: Self.colSand50, at: CGPoint(x: x, y: h / 2))
        ctx.restoreGState()
    }

    private func drawCard(ctx: CGContext, scale: CGFloat, drop: CGFloat, left: CGFloat) {
        let g = growMix * growMix * (3 - 2 * growMix)
        func lerp(_ a: CGFloat, _ b: CGFloat) -> CGFloat { a + (b - a) * g }

        let pw = currentPillWidth()
        let w = lerp(pw, Self.cardW)
        let h = lerp(Self.pillH, cardHeight)

        ctx.saveGState()
        ctx.translateBy(x: bounds.width / 2, y: bounds.height - Self.shadowPad - h / 2 + drop)
        ctx.scaleBy(x: scale, y: scale)
        ctx.translateBy(x: -w / 2, y: -h / 2)

        drawPillBody(ctx: ctx, w: w, h: h, r: lerp(Self.pillH / 2, Self.cardRadius), borderColor: Self.colVast900, shadowBlur: 18, shadowY: 4, shadowAlpha: 0.48)

        let contentAlpha = max(0, min(1, (growMix - 0.55) / 0.45))
        guard contentAlpha > 0.01 else {
            ctx.restoreGState()
            return
        }

        // Header: 16pt Yap logo (left) + 12pt 40%-opacity hint + 24pt close button (top:12, right:12)
        let headerMidY = Self.cardPad + Self.cardHeaderH / 2
        if let logo {
            let logoRect = CGRect(x: Self.cardPad, y: headerMidY - Self.cardLogoSize / 2, width: Self.cardLogoSize, height: Self.cardLogoSize)
            logo.draw(in: logoRect, from: .zero, operation: .sourceOver, fraction: contentAlpha, respectFlipped: true, hints: nil)
        }

        let hintText = "Select a text field first, then dictate"
        let hintX = Self.cardPad + Self.cardLogoSize + 8
        drawText(hintText, font: Self.cardHintFont, color: Self.colSand50.withAlphaComponent(0.40 * contentAlpha), at: CGPoint(x: hintX, y: headerMidY))

        // 24pt circular close button at top:12, right:12 (matching Wispr Flow module 16785 + 27937)
        let cx = Self.cardW - 12 - Self.cardCloseSize / 2
        let cy = 12 + Self.cardCloseSize / 2
        let closeFill = (hoveredButton == .close ? 0.25 : 0.15) * contentAlpha
        ctx.setFillColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: closeFill))
        ctx.addArc(center: CGPoint(x: cx, y: cy), radius: Self.cardCloseSize / 2, startAngle: 0, endAngle: .pi * 2, clockwise: false)
        ctx.fillPath()

        if left > 0.005 {
            ctx.setLineCap(.round)
            ctx.setLineWidth(1.4)
            ctx.setStrokeColor(Self.colSand50CG.copy(alpha: 0.7 * contentAlpha)!)
            ctx.addArc(center: CGPoint(x: cx, y: cy), radius: Self.cardCloseSize / 2 - 0.7, startAngle: -.pi / 2, endAngle: -.pi / 2 + .pi * 2 * left, clockwise: false)
            ctx.strokePath()
        }

        let arm: CGFloat = 3.6
        ctx.setLineCap(.round)
        ctx.setLineWidth(1.5)
        ctx.setStrokeColor(Self.colSand50CG.copy(alpha: contentAlpha)!)
        ctx.move(to: CGPoint(x: cx - arm, y: cy - arm))
        ctx.addLine(to: CGPoint(x: cx + arm, y: cy + arm))
        ctx.move(to: CGPoint(x: cx + arm, y: cy - arm))
        ctx.addLine(to: CGPoint(x: cx - arm, y: cy + arm))
        ctx.strokePath()

        // Body text: 14pt regular #b3b2ad (--vast-300), 20pt line height, max 3 lines
        for (i, line) in cardLines.enumerated() {
            let y = Self.cardPad + Self.cardHeaderH + 10 + Self.cardLineH * (CGFloat(i) + 0.5)
            drawText(line, font: Self.cardBodyFont, color: Self.colVast300.withAlphaComponent(contentAlpha), at: CGPoint(x: Self.cardPad, y: y))
        }

        // Copy button: exact Wispr Flow module 27937 (border-radius 8pt, --vast-600/--vast-700, 14pt semibold --sand-600)
        let copyRect = copyButtonRect()
        let isCopied = copiedAt != nil
        let btnBg = (hoveredButton == .copy && !isCopied) ? Self.colVast700 : Self.colVast600
        ctx.setFillColor(btnBg.copy(alpha: contentAlpha)!)
        ctx.addPath(CGPath(roundedRect: copyRect, cornerWidth: 8, cornerHeight: 8, transform: nil))
        ctx.fillPath()

        let btnTitle = isCopied ? "Copied" : "Copy"
        let titleW = Self.textWidth(btnTitle, font: Self.cardCopyFont)
        let symbol = isCopied ? Self.copiedSymbol : Self.copySymbol
        let iconW = symbol?.size.width ?? Self.cardCopyIcon
        let iconH = symbol?.size.height ?? Self.cardCopyIcon
        let totalW = iconW + Self.cardCopyGap + titleW
        let contentLeft = copyRect.minX + (copyRect.width - totalW) / 2

        if let symbol {
            let iconRect = CGRect(
                x: contentLeft,
                y: copyRect.midY - iconH / 2,
                width: iconW,
                height: iconH
            )
            symbol.draw(in: iconRect, from: .zero, operation: .sourceOver, fraction: contentAlpha, respectFlipped: true, hints: nil)
        }

        drawText(btnTitle, font: Self.cardCopyFont, color: Self.colSand600.withAlphaComponent(contentAlpha), at: CGPoint(x: contentLeft + iconW + Self.cardCopyGap, y: copyRect.midY))

        ctx.restoreGState()
    }

    private func drawPillBody(ctx: CGContext, w: CGFloat, h: CGFloat, r: CGFloat, borderColor: CGColor, shadowBlur: CGFloat, shadowY: CGFloat, shadowAlpha: CGFloat) {
        let clampedR = min(r, min(w, h) / 2)
        let bodyPath = CGPath(roundedRect: CGRect(x: 0, y: 0, width: w, height: h), cornerWidth: clampedR, cornerHeight: clampedR, transform: nil)

        ctx.saveGState()
        ctx.setShadow(offset: CGSize(width: 0, height: -shadowY), blur: shadowBlur, color: CGColor(srgbRed: 0, green: 0, blue: 0, alpha: shadowAlpha))
        ctx.setFillColor(Self.colShadeBlack)
        ctx.addPath(bodyPath)
        ctx.fillPath()
        ctx.restoreGState()

        ctx.setLineWidth(1.0)
        ctx.setStrokeColor(borderColor)
        let rimPath = CGPath(roundedRect: CGRect(x: 0.5, y: 0.5, width: max(1, w - 1), height: max(1, h - 1)), cornerWidth: max(0, clampedR - 0.5), cornerHeight: max(0, clampedR - 0.5), transform: nil)
        ctx.addPath(rimPath)
        ctx.strokePath()
    }

    private func drawText(_ text: String, font: NSFont, color: NSColor, at centerLeft: CGPoint) {
        let attrs: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: color]
        let str = NSAttributedString(string: text, attributes: attrs)
        let size = str.size()
        str.draw(at: CGPoint(x: centerLeft.x, y: centerLeft.y - size.height / 2))
    }

    // MARK: - Wispr Flow Waveform Math

    private func currentBarHeight(index i: Int, time: CGFloat, audioLevel: CGFloat) -> CGFloat {
        // Wispr Flow center bulge: max(0, 1 - (i - 4.5)^2 / 48)
        let d = CGFloat(i) - CGFloat(Self.barsCount - 1) / 2.0
        let bulge = max(0, 1.0 - (d * d) / 48.0)
        // Wispr Flow keyframe curve [0:1, 0.2:1.2, 0.4:1.5, 0.8:1.1, 0.9:1.3, 1:1] staggered 0.1s per bar
        let phase = (time - Self.barDelays[i]).truncatingRemainder(dividingBy: 1.0)
        let p = phase < 0 ? phase + 1.0 : phase
        let waveMult = Self.wisprWaveMult(p)
        // Maps audioLevel (0..1) cleanly from resting 2pt dots up to 16pt peak height
        let scale = 1.0 + audioLevel * 5.0
        let h = Self.barMinH * scale * bulge * waveMult
        return max(Self.barMinH, min(Self.barMaxH, h))
    }

    private static func wisprWaveMult(_ p: CGFloat) -> CGFloat {
        let keys: [(CGFloat, CGFloat)] = [(0.0, 1.0), (0.2, 1.2), (0.4, 1.5), (0.8, 1.1), (0.9, 1.3), (1.0, 1.0)]
        for i in 0..<(keys.count - 1) {
            let (t0, v0) = keys[i]
            let (t1, v1) = keys[i + 1]
            if p <= t1 {
                let u = (p - t0) / max(0.0001, t1 - t0)
                let smooth = u * u * (3 - 2 * u)
                return v0 + (v1 - v0) * smooth
            }
        }
        return 1.0
    }

    private static func wisprEaseOut(_ p: CGFloat) -> CGFloat {
        // Approximates cubic-bezier(0.05, 0.6, 0.4, 0.95)
        1 - pow(1 - p, 3.2)
    }

    // MARK: - Layout Helpers

    private var showingLabel: Bool {
        mode == .failed && failureLabelText != nil
    }

    private var failureLabelText: String? {
        switch failure {
        case .error: return nil
        case .noSpeech: return "No speech detected"
        case .cancelled: return "Cancelled"
        }
    }

    private func failedLayout() -> (CGFloat, CGFloat, CGPoint) {
        let pw: CGFloat
        if let txt = failureLabelText {
            pw = 14 + Self.textWidth(txt, font: Self.pillLabelFont) + 8 + Self.popoBtnSize + 6
        } else {
            pw = Self.errorBarsWidth
        }
        let left = (bounds.width - pw) / 2
        let center = CGPoint(x: left + pw - 6 - Self.popoBtnSize / 2, y: bounds.height - Self.shadowPad - Self.pillH / 2)
        return (left, pw, center)
    }

    private func cardOrigin() -> CGPoint {
        CGPoint(x: (bounds.width - Self.cardW) / 2, y: bounds.height - Self.shadowPad - cardHeight)
    }

    private func copyButtonRect() -> CGRect {
        let textW = max(Self.textWidth("Copy", font: Self.cardCopyFont), Self.textWidth("Copied", font: Self.cardCopyFont))
        let w = Self.cardCopyIcon + Self.cardCopyGap + textW + 2 * Self.cardCopyPadX
        return CGRect(x: Self.cardW - Self.cardPad - w, y: cardHeight - Self.cardPad - Self.cardCopyH, width: w, height: Self.cardCopyH)
    }

    private static func textWidth(_ text: String, font: NSFont) -> CGFloat {
        NSAttributedString(string: text, attributes: [.font: font]).size().width
    }

    private static func truncateSingleLine(_ text: String, font: NSFont, maxWidth: CGFloat) -> String {
        if textWidth(text, font: font) <= maxWidth { return text }
        var s = text
        while !s.isEmpty && textWidth("\(s.trimmingCharacters(in: .whitespaces))…", font: font) > maxWidth {
            s.removeLast()
        }
        return "\(s.trimmingCharacters(in: .whitespaces))…"
    }

    private static func wrapText(_ text: String, font: NSFont, maxWidth: CGFloat, maxLines: Int) -> [String] {
        func fits(_ s: String) -> Bool { textWidth(s, font: font) <= maxWidth }
        var lines: [String] = []
        var line = ""
        for word in text.split(whereSeparator: \.isWhitespace).map(String.init) {
            if lines.count > maxLines { break }
            let joined = line.isEmpty ? word : "\(line) \(word)"
            if fits(joined) {
                line = joined
                continue
            }
            if !line.isEmpty {
                lines.append(line)
                line = ""
            }
            for ch in word {
                line.append(ch)
                if !fits(line) && line.count > 1 {
                    line.removeLast()
                    lines.append(line)
                    line = String(ch)
                }
            }
        }
        if !line.isEmpty { lines.append(line) }
        if lines.count > maxLines {
            lines = Array(lines.prefix(maxLines))
            var last = lines[maxLines - 1]
            while !last.isEmpty && !fits("\(last.trimmingCharacters(in: .whitespaces))…") {
                last.removeLast()
            }
            lines[maxLines - 1] = "\(last.trimmingCharacters(in: .whitespaces))…"
        }
        return lines
    }
}

// MARK: - Moving parts

/// The ten level bars as one plain layer each, so that a frame only sends ten new heights to the window
/// server. They match the bars that `HudCanvasView` draws during transitions.
private final class HudBarsLayer: CALayer {
    private var heights: [CGFloat] = []
    private var barAlpha: CGFloat = 0

    @MainActor
    func update(alpha: CGFloat, midX: CGFloat, midY: CGFloat, height: (Int) -> CGFloat) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        if sublayers == nil { addBars() }
        let bars = sublayers ?? []
        let origin = CGPoint(x: midX - HudCanvasView.barsW / 2, y: midY)
        if position != origin { position = origin }
        if barAlpha != alpha {
            barAlpha = alpha
            let color = CGColor(srgbRed: 1, green: 1, blue: 1, alpha: alpha)
            for bar in bars { bar.backgroundColor = color }
        }
        for (i, bar) in bars.enumerated() {
            let new = height(i)
            // Less than a twentieth of a pixel can't be seen.
            if abs(new - heights[i]) > 0.02 {
                heights[i] = new
                bar.bounds = CGRect(x: 0, y: 0, width: HudCanvasView.barW, height: new)
            }
        }
        CATransaction.commit()
    }

    @MainActor
    private func addBars() {
        heights = Array(repeating: 0, count: HudCanvasView.barsCount)
        for i in 0..<HudCanvasView.barsCount {
            let bar = CALayer()
            bar.cornerRadius = HudCanvasView.barRadius
            bar.position = CGPoint(x: CGFloat(i) * (HudCanvasView.barW + HudCanvasView.barGap) + HudCanvasView.barW / 2, y: 0)
            addSublayer(bar)
        }
    }
}

/// The spinner, drawn once and turned by the window server, so waiting for a transcript costs no frames.
private final class HudSpinnerLayer: CALayer {
    private static let side: CGFloat = 18
    /// Finer than the screen, because it is shown at every angle.
    private static let oversampling: CGFloat = 2

    @MainActor
    func spin(around center: CGPoint, turned: CGFloat, scale: CGFloat, drawing: (CGContext, CGPoint) -> Void) {
        let pixels = Int(Self.side * scale * Self.oversampling)
        guard let context = CGContext(
            data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: pixels * 4,
            space: CGColorSpace(name: CGColorSpace.sRGB)!,
            bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
        ) else { return }
        // Top left origin, like the flipped view that the drawing code is written for.
        context.translateBy(x: 0, y: CGFloat(pixels))
        context.scaleBy(x: scale * Self.oversampling, y: -scale * Self.oversampling)
        drawing(context, CGPoint(x: Self.side / 2, y: Self.side / 2))

        CATransaction.begin()
        CATransaction.setDisableActions(true)
        bounds = CGRect(x: 0, y: 0, width: Self.side, height: Self.side)
        position = center
        contentsScale = scale * Self.oversampling
        minificationFilter = .trilinear
        contents = context.makeImage()
        CATransaction.commit()

        let turn = CABasicAnimation(keyPath: "transform.rotation.z")
        turn.fromValue = turned * 2 * .pi
        turn.byValue = 2 * CGFloat.pi
        turn.duration = 1
        turn.repeatCount = .infinity
        add(turn, forKey: "spin")
    }

    func stop() {
        removeAnimation(forKey: "spin")
        contents = nil
    }
}
