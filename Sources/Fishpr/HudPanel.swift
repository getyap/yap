import AppKit
import FishprCore
import Foundation

/// Why the HUD pill is offering a retry.
enum HudFailure: Equatable {
    case error
    case noSpeech
    case cancelled
}

/// Floating, non-activating macOS HUD overlay replicating srafis/fishpr's bottom pill and offer card.
@MainActor
final class HudController {
    private let panel: NSPanel
    private let view: HudCanvasView
    private var timer: Timer?
    private let onEvent: (FishprEvent) -> Void
    private let onVisibilityChanged: (Bool) -> Void
    private var lastReportedVisible = false

    init(
        logo: NSImage?,
        onEvent: @escaping (FishprEvent) -> Void,
        onVisibilityChanged: @escaping (Bool) -> Void
    ) {
        self.onEvent = onEvent
        self.onVisibilityChanged = onVisibilityChanged

        let panel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 424, height: 240),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        panel.level = .statusBar
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.ignoresMouseEvents = true
        panel.hidesOnDeactivate = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        panel.isMovable = false

        let view = HudCanvasView(logo: logo)
        panel.contentView = view

        self.panel = panel
        self.view = view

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
        view.onInteractivityChanged = { [weak self] interactive in
            self?.panel.ignoresMouseEvents = !interactive
        }
        view.onDesiredSizeChanged = { [weak self] size in
            self?.positionPanel(size: size)
        }
    }

    func show() {
        ensureRunning()
        view.setMode(.recording)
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

    func hide() {
        view.beginHide()
        reportVisible(false)
    }

    func setLevel(_ level: Float) {
        view.targetLevel = CGFloat(level)
    }

    func snapshotPNG(to url: URL) {
        // Advance animation clock so entrance/morph settles cleanly for visual verification.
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

    private func ensureRunning() {
        guard timer == nil else { return }
        let t = Timer(timeInterval: 1.0 / 60.0, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.view.tick()
            }
        }
        RunLoop.main.add(t, forMode: .common)
        timer = t
    }

    private func finishHide() {
        timer?.invalidate()
        timer = nil
        panel.orderOut(nil)
        panel.ignoresMouseEvents = true
        reportVisible(false)
    }

    private func reportVisible(_ visible: Bool) {
        guard visible != lastReportedVisible else { return }
        lastReportedVisible = visible
        onVisibilityChanged(visible)
    }

    private func positionPanel(size: CGSize) {
        // Prefer the screen containing the mouse pointer (active workspace display).
        let mouse = NSEvent.mouseLocation
        let screen = NSScreen.screens.first { NSMouseInRect(mouse, $0.frame, false) } ?? NSScreen.main ?? NSScreen.screens.first
        guard let frame = screen?.frame else { return }
        let bottomMargin: CGFloat = 96 - HudCanvasView.margin
        let x = round(frame.midX - size.width / 2.0)
        let y = round(frame.minY + bottomMargin)
        let rect = NSRect(x: x, y: y, width: size.width, height: size.height)
        if panel.frame != rect {
            panel.setFrame(rect, display: false)
            view.frame = NSRect(origin: .zero, size: size)
        }
    }
}

// MARK: - CoreGraphics Canvas View (exact visual parity with srafis/fishpr/src/hud.rs)

private final class HudCanvasView: NSView {
    enum Mode: Equatable {
        case recording
        case busy
        case failed
        case offer
    }

    enum Phase: Equatable {
        case hidden
        case entering
        case shown
        case leaving
    }

    enum ButtonKind: Equatable {
        case retry
        case close
        case copy
    }

    // Geometry constants matching srafis/fishpr/src/hud.rs
    static let margin: CGFloat = 12
    private static let height: CGFloat = 33
    private static let pad: CGFloat = 16.5
    private static let barsCount = 10
    private static let barW: CGFloat = 3
    private static let barGap: CGFloat = 3
    private static let barsW: CGFloat = CGFloat(barsCount) * barW + CGFloat(barsCount - 1) * barGap
    private static let barMaxH: CGFloat = 18
    private static let slot: CGFloat = 21
    private static let slotGap: CGFloat = 10.5
    private static let slotInset: CGFloat = (height - slot) / 2
    private static let slotW: CGFloat = slotGap + slot + slotInset - pad
    private static let surfaceH: CGFloat = height + 2 * margin

    private static let enterSecs: CGFloat = 0.45
    private static let leaveSecs: CGFloat = 0.18
    private static let retrySecs: CGFloat = 10.0
    private static let cancelledSecs: CGFloat = 3.0
    private static let offerSecs: CGFloat = 10.0
    private static let copiedSecs: CGFloat = 0.7
    private static let morphRate: CGFloat = 14.0
    private static let meterAttack: CGFloat = 30.0
    private static let meterRelease: CGFloat = 8.0

    // Card constants
    private static let cardW: CGFloat = 400
    private static let cardPad: CGFloat = 18
    private static let cardRadius: CGFloat = 24
    private static let cardGap: CGFloat = 12
    private static let headerH: CGFloat = 30
    private static let logoSize: CGFloat = 24
    private static let closeSize: CGFloat = 28
    private static let lineH: CGFloat = 23
    private static let maxLines = 4
    private static let copyH: CGFloat = 34
    private static let copyPad: CGFloat = 16
    private static let copyIcon: CGFloat = 14
    private static let copyIconGap: CGFloat = 7

    private static let pillFont = NSFont.systemFont(ofSize: 15, weight: .medium)
    private static let hintFont = NSFont.systemFont(ofSize: 13.5, weight: .medium)
    private static let bodyFont = NSFont.systemFont(ofSize: 15.5, weight: .regular)

    var onRetry: (() -> Void)?
    var onCopy: (() -> Void)?
    var onHideFinished: (() -> Void)?
    var onInteractivityChanged: ((Bool) -> Void)?
    var onDesiredSizeChanged: ((CGSize) -> Void)?

    var targetLevel: CGFloat = 0

    private let logo: NSImage?
    private var mode: Mode = .recording
    private var phase: Phase = .hidden
    private var failure: HudFailure = .error

    private var started = CFAbsoluteTimeGetCurrent()
    private var since = CFAbsoluteTimeGetCurrent()
    private var lastFrame = CFAbsoluteTimeGetCurrent()

    private var level: CGFloat = 0
    private var open: CGFloat = 0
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
    private var cardHeight: CGFloat = 160

    override var isFlipped: Bool { true }

    init(logo: NSImage?) {
        self.logo = logo
        super.init(frame: .zero)
        wantsLayer = true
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
            return CGSize(width: ceil(Self.cardW + 2 * Self.margin), height: ceil(cardHeight + 2 * Self.margin))
        }
        let w1 = Self.textWidth("No speech detected", font: Self.pillFont)
        let w2 = Self.textWidth("Cancelled", font: Self.pillFont)
        let widest = max(Self.barsW, max(w1, w2))
        return CGSize(width: ceil(Self.pillWidth(widest, open: 1) * 1.1 + 8), height: Self.surfaceH)
    }

    func setMode(_ newMode: Mode) {
        let wasHidden = (phase == .hidden)
        let wasOffer = (mode == .offer)
        mode = newMode
        copiedAt = nil

        switch newMode {
        case .failed:
            limit = (failure == .cancelled) ? Self.cancelledSecs : Self.retrySecs
        case .offer:
            limit = Self.offerSecs
        case .recording, .busy:
            break
        }
        countdown = limit

        let now = CFAbsoluteTimeGetCurrent()
        if wasHidden || (wasOffer && newMode != .offer) {
            phase = .entering
            since = now
            started = now
            lastFrame = now
            hovered = false
            hoveredButton = nil
            level = 0
            targetLevel = 0
            open = (newMode == .recording) ? 0 : 1
            busyMix = (newMode == .busy) ? 1 : 0
            failedMix = (newMode == .failed) ? 1 : 0
            labelledMix = showingLabel ? 1 : 0
            growMix = (newMode == .offer) ? 1 : 0
        } else if phase == .leaving {
            phase = .entering
            since = now
        }

        let interactive = (newMode == .failed || newMode == .offer) && phase != .leaving
        onInteractivityChanged?(interactive)
        onDesiredSizeChanged?(desiredSurfaceSize)
        needsDisplay = true
    }

    func setFailure(_ why: HudFailure) {
        failure = why
        setMode(.failed)
    }

    func setOffer(_ text: String) {
        cardLines = Self.wrapText(text, font: Self.bodyFont, maxWidth: Self.cardW - 2 * Self.cardPad, maxLines: Self.maxLines)
        cardHeight = Self.cardPad + Self.headerH + Self.cardGap + Self.lineH * CGFloat(max(1, cardLines.count)) + Self.cardGap + Self.copyH + Self.cardPad
        setMode(.offer)
    }

    func settleForSnapshot() {
        phase = .shown
        level = targetLevel
        open = (mode == .recording) ? 0 : 1
        busyMix = (mode == .busy) ? 1 : 0
        failedMix = (mode == .failed) ? 1 : 0
        labelledMix = showingLabel ? 1 : 0
        growMix = (mode == .offer) ? 1 : 0
        needsDisplay = true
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

    func tick() {
        guard phase != .hidden else { return }
        let now = CFAbsoluteTimeGetCurrent()
        let dt = min(0.1, max(0.001, CGFloat(now - lastFrame)))
        lastFrame = now

        if (mode == .failed || mode == .offer) && phase != .leaving && !hovered {
            countdown -= dt
            if countdown <= 0 {
                beginHide()
            }
        }
        if mode == .offer && phase != .leaving, let copiedAt, CGFloat(now - copiedAt) >= Self.copiedSecs {
            beginHide()
        }

        let effTarget = (mode == .recording) ? targetLevel : 0
        let rate = (effTarget > level) ? Self.meterAttack : Self.meterRelease
        level += (effTarget - level) * min(1, rate * dt)

        let morph = min(1, Self.morphRate * dt)
        open += ((mode != .recording ? 1 : 0) - open) * morph
        busyMix += ((mode == .busy ? 1 : 0) - busyMix) * morph
        failedMix += ((mode == .failed ? 1 : 0) - failedMix) * morph
        labelledMix += ((showingLabel ? 1 : 0) - labelledMix) * morph
        growMix += ((mode == .offer ? 1 : 0) - growMix) * morph

        if phase == .leaving && CGFloat(now - since) >= Self.leaveSecs {
            phase = .hidden
            onHideFinished?()
            return
        }
        needsDisplay = true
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
        var isInsideShape = false
        var btn: ButtonKind?

        if mode == .failed {
            let (left, pw, center) = failedLayout()
            let pillRect = CGRect(x: left, y: bounds.height - Self.margin - Self.height, width: pw, height: Self.height)
            isInsideShape = pillRect.contains(pt)
            if hypot(pt.x - center.x, pt.y - center.y) <= Self.slot / 2 + 2 {
                btn = .retry
            }
        } else if mode == .offer {
            let origin = cardOrigin()
            let rect = CGRect(x: origin.x, y: origin.y, width: Self.cardW, height: cardHeight)
            isInsideShape = rect.contains(pt)
            if isInsideShape {
                let lx = pt.x - origin.x
                let ly = pt.y - origin.y
                let closeCenter = CGPoint(x: Self.cardW - Self.cardPad - Self.closeSize / 2, y: Self.cardPad + Self.headerH / 2)
                let copyRect = self.copyButtonRect()
                if hypot(lx - closeCenter.x, ly - closeCenter.y) <= Self.closeSize / 2 + 2 {
                    btn = .close
                } else if copyRect.contains(CGPoint(x: lx, y: ly)) {
                    btn = .copy
                }
            }
        }

        hovered = isInsideShape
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

        let zoom: CGFloat
        let drop: CGFloat
        let opacity: CGFloat
        switch phase {
        case .entering:
            let p = min(1, elapsed / Self.enterSecs)
            if p >= 1 { phase = .shown }
            let e = Self.bounce(p)
            zoom = 0.6 + 0.4 * e
            drop = 10.5 * (1 - e)
            opacity = min(1, p * 4)
        case .shown:
            zoom = 1; drop = 0; opacity = 1
        case .leaving:
            let p = min(1, elapsed / Self.leaveSecs)
            zoom = 1 - 0.25 * p * p
            drop = 4.5 * p * p
            opacity = 1 - p
        case .hidden:
            return
        }

        ctx.saveGState()
        ctx.setAlpha(max(0, min(1, opacity)))

        let leftFraction = max(0, min(1, countdown / max(0.01, limit)))
        if growMix > 0.001 {
            drawCard(ctx: ctx, zoom: zoom, drop: drop, left: leftFraction)
        }
        drawPill(ctx: ctx, time: time, zoom: zoom, drop: drop, left: leftFraction)
        ctx.restoreGState()
    }

    private func drawPill(ctx: CGContext, time: CGFloat, zoom: CGFloat, drop: CGFloat, left: CGFloat) {
        let fade = max(0, min(1, 1 - 4 * growMix))
        guard fade > 0.01 else { return }

        let labelText = failureLabelText ?? "No speech detected"
        let labelW = Self.textWidth(labelText, font: Self.pillFont)
        let pw = Self.pillWidth(Self.barsW + (labelW - Self.barsW) * labelledMix, open: open)
        let cy = Self.height / 2

        ctx.saveGState()
        ctx.translateBy(x: bounds.width / 2, y: bounds.height - Self.margin - cy + drop)
        ctx.scaleBy(x: zoom, y: zoom)
        ctx.translateBy(x: -pw / 2, y: -cy)

        if growMix < 0.001 {
            drawShape(ctx: ctx, w: pw, h: Self.height, r: Self.height / 2, fillAlpha: 0.94)
        }

        // Level bars
        let barsAlpha = (1 - labelledMix) * fade
        if barsAlpha > 0.01 {
            let mid = CGFloat(Self.barsCount - 1) / 2
            let r = 1.0
            let g = 1.0 + (92.0 / 255.0 - 1.0) * failedMix
            let b = 1.0 + (92.0 / 255.0 - 1.0) * failedMix
            let a = (0.55 + 0.45 * level + 0.25 * failedMix) * barsAlpha
            ctx.setFillColor(CGColor(srgbRed: r, green: g, blue: b, alpha: min(1, a)))

            for i in 0..<Self.barsCount {
                let f = CGFloat(i)
                let d = f - mid
                let wave = 0.5 * sin(time * 5.3 + f * 1.4) + 0.5 * sin(time * 3.1 + f * 2.3)
                let speech = level * (1 - 0.5 * pow(d / mid, 2)) * (0.75 + 0.25 * wave)
                let ripple = busyMix * 0.3 * pow(max(0, sin(time * 7.0 - f * 0.6)), 3)
                let barH = Self.barW + (Self.barMaxH - Self.barW) * min(1, speech + ripple)
                let x = Self.pad + f * (Self.barW + Self.barGap)
                let rect = CGRect(x: x, y: cy - barH / 2, width: Self.barW, height: barH)
                ctx.addPath(CGPath(roundedRect: rect, cornerWidth: Self.barW / 2, cornerHeight: Self.barW / 2, transform: nil))
                ctx.fillPath()
            }
        }

        // Failure label (No speech detected / Cancelled)
        if labelledMix > 0.01, let text = failureLabelText {
            drawText(text, font: Self.pillFont, color: NSColor.white.withAlphaComponent(0.92 * labelledMix * fade), at: CGPoint(x: Self.pad, y: cy))
        }

        let sx = pw - Self.slotInset - Self.slot / 2
        let sy = cy

        // Busy spinner
        let spinAlpha = busyMix * open * fade
        if spinAlpha > 0.01 {
            ctx.setLineCap(.round)
            ctx.setLineWidth(1.9)
            ctx.setStrokeColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.18 * spinAlpha))
            ctx.addArc(center: CGPoint(x: sx, y: sy), radius: 6, startAngle: 0, endAngle: .pi * 2, clockwise: false)
            ctx.strokePath()

            let start = time * .pi * 2 * 1.1
            ctx.setStrokeColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.95 * spinAlpha))
            ctx.addArc(center: CGPoint(x: sx, y: sy), radius: 6, startAngle: start, endAngle: start + 1.9, clockwise: false)
            ctx.strokePath()
        }

        // Retry button with countdown ring
        let failAlpha = failedMix * open * fade
        if failAlpha > 0.01 {
            let fill = (hoveredButton == .retry ? 0.24 : 0.12) * failAlpha
            ctx.setFillColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: fill))
            ctx.addArc(center: CGPoint(x: sx, y: sy), radius: Self.slot / 2, startAngle: 0, endAngle: .pi * 2, clockwise: false)
            ctx.fillPath()

            if left > 0.005 {
                ctx.setLineCap(.round)
                ctx.setLineWidth(1.9)
                ctx.setStrokeColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.9 * failAlpha))
                ctx.addArc(center: CGPoint(x: sx, y: sy), radius: Self.slot / 2 - 0.95, startAngle: -.pi / 2, endAngle: -.pi / 2 + .pi * 2 * left, clockwise: false)
                ctx.strokePath()
            }

            // Clockwise refresh arrow
            let start: CGFloat = -.pi / 2 + 0.9
            let sweep: CGFloat = .pi * 2 - 1.2
            let radius: CGFloat = 4.5
            ctx.setLineCap(.round)
            ctx.setLineWidth(1.5)
            ctx.setStrokeColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: failAlpha))
            ctx.addArc(center: CGPoint(x: sx, y: sy), radius: radius, startAngle: start, endAngle: start + sweep, clockwise: false)
            ctx.strokePath()

            let end = start + sweep
            let tipX = sx + radius * cos(end)
            let tipY = sy + radius * sin(end)
            let tx = -sin(end), ty = cos(end)
            let nx = cos(end), ny = sin(end)
            ctx.setFillColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: failAlpha))
            ctx.beginPath()
            ctx.move(to: CGPoint(x: tipX + 2.25 * tx, y: tipY + 2.25 * ty))
            ctx.addLine(to: CGPoint(x: tipX + 2.4 * nx - 0.75 * tx, y: tipY + 2.4 * ny - 0.75 * ty))
            ctx.addLine(to: CGPoint(x: tipX - 2.4 * nx - 0.75 * tx, y: tipY - 2.4 * ny - 0.75 * ty))
            ctx.closePath()
            ctx.fillPath()
        }

        ctx.restoreGState()
    }

    private func drawCard(ctx: CGContext, zoom: CGFloat, drop: CGFloat, left: CGFloat) {
        let g = growMix * growMix * (3 - 2 * growMix)
        func lerp(_ a: CGFloat, _ b: CGFloat) -> CGFloat { a + (b - a) * g }

        let baseLabelW = Self.textWidth("No speech detected", font: Self.pillFont)
        let pw = Self.pillWidth(Self.barsW + (baseLabelW - Self.barsW) * labelledMix, open: open)
        let w = lerp(pw, Self.cardW)
        let h = lerp(Self.height, cardHeight)

        ctx.saveGState()
        ctx.translateBy(x: bounds.width / 2, y: bounds.height - Self.margin - h / 2 + drop)
        ctx.scaleBy(x: zoom, y: zoom)
        ctx.translateBy(x: -w / 2, y: -h / 2)

        drawShape(ctx: ctx, w: w, h: h, r: lerp(Self.height / 2, Self.cardRadius), fillAlpha: lerp(0.94, 1.0))

        let contentAlpha = max(0, min(1, (growMix - 0.6) / 0.4))
        guard contentAlpha > 0.01 else {
            ctx.restoreGState()
            return
        }

        // Logo
        if let logo {
            let logoRect = CGRect(x: Self.cardPad, y: Self.cardPad + (Self.headerH - Self.logoSize) / 2, width: Self.logoSize, height: Self.logoSize)
            logo.draw(in: logoRect, from: .zero, operation: .sourceOver, fraction: contentAlpha, respectFlipped: true, hints: nil)
        }

        // Close button + countdown ring
        let cx = Self.cardW - Self.cardPad - Self.closeSize / 2
        let cy = Self.cardPad + Self.headerH / 2

        let hintText = "Select a text field first, then dictate"
        let hintW = Self.textWidth(hintText, font: Self.hintFont)
        drawText(hintText, font: Self.hintFont, color: NSColor.white.withAlphaComponent(0.5 * contentAlpha), at: CGPoint(x: cx - Self.closeSize / 2 - 10 - hintW, y: cy))

        let closeFill = (hoveredButton == .close ? 0.16 : 0.06) * contentAlpha
        ctx.setFillColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: closeFill))
        ctx.addArc(center: CGPoint(x: cx, y: cy), radius: Self.closeSize / 2, startAngle: 0, endAngle: .pi * 2, clockwise: false)
        ctx.fillPath()

        ctx.setLineCap(.round)
        ctx.setLineWidth(1.6)
        ctx.setStrokeColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.2 * contentAlpha))
        ctx.addArc(center: CGPoint(x: cx, y: cy), radius: Self.closeSize / 2 - 0.9, startAngle: 0, endAngle: .pi * 2, clockwise: false)
        ctx.strokePath()

        if left > 0.005 {
            ctx.setStrokeColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.85 * contentAlpha))
            ctx.addArc(center: CGPoint(x: cx, y: cy), radius: Self.closeSize / 2 - 0.9, startAngle: -.pi / 2, endAngle: -.pi / 2 + .pi * 2 * left, clockwise: false)
            ctx.strokePath()
        }

        let arm: CGFloat = 4.25
        ctx.setLineWidth(1.7)
        ctx.setStrokeColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: contentAlpha))
        ctx.move(to: CGPoint(x: cx - arm, y: cy - arm))
        ctx.addLine(to: CGPoint(x: cx + arm, y: cy + arm))
        ctx.move(to: CGPoint(x: cx + arm, y: cy - arm))
        ctx.addLine(to: CGPoint(x: cx - arm, y: cy + arm))
        ctx.strokePath()

        // Wrapped transcript lines
        for (i, line) in cardLines.enumerated() {
            let y = Self.cardPad + Self.headerH + Self.cardGap + Self.lineH * (CGFloat(i) + 0.5)
            drawText(line, font: Self.bodyFont, color: NSColor.white.withAlphaComponent(0.88 * contentAlpha), at: CGPoint(x: Self.cardPad, y: y))
        }

        // Copy button
        let copyRect = copyButtonRect()
        let isCopied = copiedAt != nil
        let copyFill = (hoveredButton == .copy && !isCopied ? 0.5 : 0.4) * contentAlpha
        ctx.setFillColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: copyFill))
        ctx.addPath(CGPath(roundedRect: copyRect, cornerWidth: 10, cornerHeight: 10, transform: nil))
        ctx.fillPath()

        let btnTitle = isCopied ? "Copied" : "Copy"
        let titleW = Self.textWidth(btnTitle, font: Self.pillFont)
        let contentLeft = copyRect.minX + (copyRect.width - Self.copyIcon - Self.copyIconGap - titleW) / 2
        let iconY = copyRect.minY + (copyRect.height - Self.copyIcon) / 2
        ctx.setLineCap(.round)
        ctx.setLineJoin(.round)
        ctx.setLineWidth(1.5)
        ctx.setStrokeColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: contentAlpha))

        if isCopied {
            let k = Self.copyIcon / 14
            ctx.move(to: CGPoint(x: contentLeft + 1.5 * k, y: iconY + 7.5 * k))
            ctx.addLine(to: CGPoint(x: contentLeft + 5.5 * k, y: iconY + 11.5 * k))
            ctx.addLine(to: CGPoint(x: contentLeft + 12.5 * k, y: iconY + 3.0 * k))
            ctx.strokePath()
        } else {
            let s = Self.copyIcon * 0.7
            let o = Self.copyIcon - s
            let back = CGRect(x: contentLeft, y: iconY, width: s, height: s)
            let front = CGRect(x: contentLeft + o, y: iconY + o, width: s, height: s)
            ctx.addPath(CGPath(roundedRect: back, cornerWidth: 2, cornerHeight: 2, transform: nil))
            ctx.addPath(CGPath(roundedRect: front, cornerWidth: 2, cornerHeight: 2, transform: nil))
            ctx.strokePath()
        }

        drawText(btnTitle, font: Self.pillFont, color: NSColor.white.withAlphaComponent(contentAlpha), at: CGPoint(x: contentLeft + Self.copyIcon + Self.copyIconGap, y: copyRect.midY))

        ctx.restoreGState()
    }

    private func drawShape(ctx: CGContext, w: CGFloat, h: CGFloat, r: CGFloat, fillAlpha: CGFloat) {
        let clampedR = min(r, min(w, h) / 2)
        ctx.setFillColor(CGColor(srgbRed: 10.0 / 255.0, green: 10.0 / 255.0, blue: 10.0 / 255.0, alpha: fillAlpha))
        ctx.addPath(CGPath(roundedRect: CGRect(x: 0, y: 0, width: w, height: h), cornerWidth: clampedR, cornerHeight: clampedR, transform: nil))
        ctx.fillPath()

        ctx.setLineWidth(1.0)
        ctx.setStrokeColor(CGColor(srgbRed: 48.0 / 255.0, green: 48.0 / 255.0, blue: 47.0 / 255.0, alpha: 1.0))
        ctx.addPath(CGPath(roundedRect: CGRect(x: 0.5, y: 0.5, width: max(1, w - 1), height: max(1, h - 1)), cornerWidth: max(0, clampedR - 0.5), cornerHeight: max(0, clampedR - 0.5), transform: nil))
        ctx.strokePath()
    }

    private func drawText(_ text: String, font: NSFont, color: NSColor, at centerLeft: CGPoint) {
        let attrs: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: color]
        let str = NSAttributedString(string: text, attributes: attrs)
        let size = str.size()
        str.draw(at: CGPoint(x: centerLeft.x, y: centerLeft.y - size.height / 2))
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
        let content = failureLabelText.map { Self.textWidth($0, font: Self.pillFont) } ?? Self.barsW
        let pw = Self.pillWidth(content, open: 1)
        let left = (bounds.width - pw) / 2
        let center = CGPoint(x: left + pw - Self.slotInset - Self.slot / 2, y: bounds.height - Self.margin - Self.height / 2)
        return (left, pw, center)
    }

    private func cardOrigin() -> CGPoint {
        CGPoint(x: (bounds.width - Self.cardW) / 2, y: bounds.height - Self.margin - cardHeight)
    }

    private func copyButtonRect() -> CGRect {
        let w = Self.copyIcon + Self.copyIconGap + max(Self.textWidth("Copy", font: Self.pillFont), Self.textWidth("Copied", font: Self.pillFont)) + 2 * Self.copyPad
        return CGRect(x: Self.cardW - Self.cardPad - w, y: cardHeight - Self.cardPad - Self.copyH, width: w, height: Self.copyH)
    }

    private static func pillWidth(_ content: CGFloat, open: CGFloat) -> CGFloat {
        pad + content + pad + slotW * open
    }

    private static func bounce(_ p: CGFloat) -> CGFloat {
        1 - exp(-6 * p) * cos(3 * .pi * p)
    }

    private static func textWidth(_ text: String, font: NSFont) -> CGFloat {
        NSAttributedString(string: text, attributes: [.font: font]).size().width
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
