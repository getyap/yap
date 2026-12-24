import AppKit
import CoreText
import SwiftUI
import YapCore

/// History list: a native `NSTableView` for scrolling (precomputed fixed row heights, cell recycling,
/// no SwiftUI `List` height-estimate drift) whose cells host the original v0.5.2 SwiftUI row view,
/// so rows look and behave exactly as before. Hover is tracked once at table level so rows that
/// scroll out from under a still cursor never keep a stale highlight.
struct HistoryTableView: NSViewRepresentable {
    let items: [HistoryListItem]
    let selectedID: String?
    let isWindowKey: Bool
    let playingID: String?
    let copiedID: String?
    var highlights: [String: [Range<Int>]] = [:]

    let onSelect: (String) -> Void
    let onCopy: (HistoryEntry) -> Void
    let onPlay: (HistoryEntry) -> Void
    let onSave: (HistoryEntry) -> Void
    let onShowInFinder: (HistoryEntry) -> Void
    let onDelete: (HistoryEntry) -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(parent: self)
    }

    func makeNSView(context: Context) -> NSScrollView {
        let scrollView = NSScrollView()
        scrollView.drawsBackground = false
        scrollView.hasVerticalScroller = true
        scrollView.hasHorizontalScroller = false
        scrollView.autohidesScrollers = true
        scrollView.borderType = .noBorder

        let tableView = HistoryNSTableView()
        tableView.coordinator = context.coordinator
        tableView.headerView = nil
        tableView.backgroundColor = .clear
        tableView.selectionHighlightStyle = .none
        tableView.intercellSpacing = .zero
        tableView.usesAutomaticRowHeights = false
        tableView.allowsEmptySelection = true
        tableView.allowsMultipleSelection = false
        tableView.focusRingType = .none
        tableView.style = .plain
        tableView.rowSizeStyle = .custom
        tableView.setDraggingSourceOperationMask(.copy, forLocal: false)
        tableView.draggingDestinationFeedbackStyle = .none

        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("HistoryColumn"))
        column.resizingMask = .autoresizingMask
        tableView.addTableColumn(column)
        tableView.columnAutoresizingStyle = .uniformColumnAutoresizingStyle

        tableView.dataSource = context.coordinator
        tableView.delegate = context.coordinator
        tableView.target = context.coordinator
        tableView.action = #selector(Coordinator.handleTableClick)
        tableView.doubleAction = #selector(Coordinator.handleTableDoubleClick)

        let ctxMenu = NSMenu()
        ctxMenu.delegate = context.coordinator
        tableView.menu = ctxMenu

        scrollView.documentView = tableView
        scrollView.postsFrameChangedNotifications = true
        scrollView.contentView.postsBoundsChangedNotifications = true
        context.coordinator.attach(scrollView: scrollView, tableView: tableView)
        context.coordinator.update(from: self, initial: true)
        return scrollView
    }

    func updateNSView(_ scrollView: NSScrollView, context: Context) {
        context.coordinator.update(from: self, initial: false)
    }

    // MARK: - Coordinator

    @MainActor
    final class Coordinator: NSObject, NSTableViewDataSource, NSTableViewDelegate, NSMenuDelegate {
        private static let headerIdentifier = NSUserInterfaceItemIdentifier("HistoryHeaderCell")
        private static let entryIdentifier = NSUserInterfaceItemIdentifier("HistoryEntryCell")

        var parent: HistoryTableView
        private weak var scrollView: NSScrollView?
        private weak var tableView: HistoryNSTableView?

        private var items: [HistoryListItem] = []
        private var rowIndexByEntryID: [String: Int] = [:]
        private var cachedHeights: [CGFloat] = []
        private var measuredWidth: CGFloat = 0

        private var selectedID: String?
        private var isWindowKey: Bool = true
        private var playingID: String?
        private var copiedID: String?
        private var highlights: [String: [Range<Int>]] = [:]
        /// Row under the cursor, tracked once for the whole table so scrolling can't leave stale highlights.
        private var hoveredRow: Int = -1

        /// Reusable off-screen SwiftUI host used once per width to calibrate exact 1–4 line row heights.
        private let measuringHost = NSHostingController(rootView: AnyView(EmptyView()))
        private var headerHeight: CGFloat = 0
        /// Calibrated heights for 1, 2, 3, and 4 text lines without a divider at `calibratedWidth`.
        private var calibratedWidth: CGFloat = 0
        private var lineHeightsNoDivider: [CGFloat] = [34, 51, 68, 85]
        private var dividerDelta: CGFloat = 1
        /// Cached line count (1...4) per entry ID for `calibratedWidth` so search/inserts/deletes are O(1).
        private var lineCountCache: [String: Int] = [:]
        private static let bodyFontAttributes: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: NSFont.systemFontSize)
        ]

        init(parent: HistoryTableView) {
            self.parent = parent
            super.init()
        }

        func attach(scrollView: NSScrollView, tableView: HistoryNSTableView) {
            self.scrollView = scrollView
            self.tableView = tableView
            NotificationCenter.default.addObserver(
                self,
                selector: #selector(handleContentViewFrameChanged),
                name: NSView.frameDidChangeNotification,
                object: scrollView.contentView
            )
            NotificationCenter.default.addObserver(
                self,
                selector: #selector(handleContentViewBoundsChanged),
                name: NSView.boundsDidChangeNotification,
                object: scrollView.contentView
            )
        }

        @objc private func handleContentViewFrameChanged() {
            handleWidthChangeIfNeeded()
        }

        @objc private func handleContentViewBoundsChanged() {
            // Content moved under a stationary cursor: re-evaluate which row is hovered.
            updateHoverFromMouseLocation()
        }

        func update(from newParent: HistoryTableView, initial: Bool) {
            let itemsChanged = initial || (items != newParent.items)
            let visualStateChanged = initial
                || selectedID != newParent.selectedID
                || isWindowKey != newParent.isWindowKey
                || playingID != newParent.playingID
                || copiedID != newParent.copiedID
                || highlights != newParent.highlights

            parent = newParent
            selectedID = newParent.selectedID
            isWindowKey = newParent.isWindowKey
            playingID = newParent.playingID
            copiedID = newParent.copiedID
            highlights = newParent.highlights

            guard let tableView else { return }

            if itemsChanged {
                let anchor = initial ? nil : captureScrollAnchor()
                items = newParent.items
                rebuildIndex()
                recomputeHeights(forWidth: effectiveWidth())
                tableView.reloadData()
                if !items.isEmpty {
                    // Prime NSTableView's cumulative height array so document height is exact from frame 0.
                    _ = tableView.rect(ofRow: items.count - 1)
                }
                if let anchor {
                    restoreScrollAnchor(anchor)
                }
                updateHoverFromMouseLocation()
                return
            }

            if visualStateChanged {
                refreshVisibleCells()
            }
        }

        private func rebuildIndex() {
            rowIndexByEntryID.removeAll(keepingCapacity: true)
            for (idx, item) in items.enumerated() {
                if case .entry(let entry, _, _) = item {
                    rowIndexByEntryID[entry.id] = idx
                }
            }
        }

        // MARK: - Row Heights

        private func effectiveWidth() -> CGFloat {
            let viewWidth = scrollView?.contentView.bounds.width ?? tableView?.bounds.width ?? 440
            return floor(viewWidth > 100 ? viewWidth : 440)
        }

        private func measure(_ view: some View, width: CGFloat) -> CGFloat {
            measuringHost.rootView = AnyView(view)
            let contentWidth = width - HistoryRowContent.listHorizontalInsets
            return ceil(measuringHost.sizeThatFits(in: CGSize(width: contentWidth, height: .infinity)).height)
        }

        /// Calibrates exact SwiftUI heights for 1–4 lines + header once per width (6 host calls total
        /// instead of O(N) SwiftUI layouts across hundreds of history rows).
        private func calibrateHeightsIfNeeded(forWidth width: CGFloat) {
            guard abs(calibratedWidth - width) >= 1 else { return }
            calibratedWidth = width
            lineCountCache.removeAll(keepingCapacity: true)
            headerHeight = measure(HistoryHeaderContent(day: "Today"), width: width)

            let dummyURL = URL(fileURLWithPath: "/dev/null")
            let sampleID = "2026-01-01_12-00-00"
            let h1 = measure(HistoryRowContent.measuring(entry: HistoryEntry(id: sampleID, text: "Ag", audioURL: dummyURL), hasDivider: false), width: width)
            let h1Div = measure(HistoryRowContent.measuring(entry: HistoryEntry(id: sampleID, text: "Ag", audioURL: dummyURL), hasDivider: true), width: width)
            let h2 = measure(HistoryRowContent.measuring(entry: HistoryEntry(id: sampleID, text: "Ag\nAg", audioURL: dummyURL), hasDivider: false), width: width)
            let h3 = measure(HistoryRowContent.measuring(entry: HistoryEntry(id: sampleID, text: "Ag\nAg\nAg", audioURL: dummyURL), hasDivider: false), width: width)
            let h4 = measure(HistoryRowContent.measuring(entry: HistoryEntry(id: sampleID, text: "Ag\nAg\nAg\nAg", audioURL: dummyURL), hasDivider: false), width: width)
            lineHeightsNoDivider = [h1, h2, h3, h4]
            dividerDelta = max(0, h1Div - h1)
        }

        private func lineCount(for entry: HistoryEntry, textWidth: CGFloat) -> Int {
            if let cached = lineCountCache[entry.id] {
                return cached
            }
            let text = entry.text
            let count: Int
            // O(1) fast path: short single-line ASCII strings cannot wrap at this width.
            let maxGuaranteedSingleLineChars = Int(textWidth / 10.5)
            if text.isEmpty {
                count = 1
            } else if text.utf8.count <= maxGuaranteedSingleLineChars &&
                      text.utf8.allSatisfy({ $0 >= 0x20 && $0 < 0x7F }) {
                count = 1
            } else {
                count = Self.coreTextLineCount(text, maxWidth: Double(textWidth), limit: 4)
            }
            lineCountCache[entry.id] = count
            return count
        }

        /// Counts visual lines up to `limit` using CoreText's line breaker directly, stopping early
        /// after 4 lines so even long transcripts take microseconds.
        private static func coreTextLineCount(_ text: String, maxWidth: Double, limit: Int) -> Int {
            let attr = NSAttributedString(string: text, attributes: bodyFontAttributes)
            let totalUTF16 = attr.length
            guard totalUTF16 > 0 else { return 1 }
            let typesetter = CTTypesetterCreateWithAttributedString(attr)
            var index = 0
            var lines = 0
            while index < totalUTF16 && lines < limit {
                let step = CTTypesetterSuggestLineBreak(typesetter, index, maxWidth)
                if step <= 0 { break }
                index += step
                lines += 1
            }
            return max(1, min(limit, lines))
        }

        private func recomputeHeights(forWidth width: CGFloat) {
            measuredWidth = width
            calibrateHeightsIfNeeded(forWidth: width)
            cachedHeights.removeAll(keepingCapacity: true)
            cachedHeights.reserveCapacity(items.count)

            let contentWidth = width - HistoryRowContent.listHorizontalInsets
            // outerPadding*2 (16) + cardPadding*2 (20) + time (48) + 2*spacing (24) + actions (68) = 176
            let textWidth = max(40, contentWidth - (2 * HistoryRowContent.outerPadding + 2 * HistoryRowContent.cardPadding + 48 + 24 + HistoryRowContent.actionsWidth))

            for item in items {
                switch item {
                case .header:
                    cachedHeights.append(headerHeight)
                case .entry(let entry, let showDivider, _):
                    let lines = lineCount(for: entry, textWidth: textWidth)
                    let base = lineHeightsNoDivider[lines - 1]
                    cachedHeights.append(showDivider ? base + dividerDelta : base)
                }
            }
        }

        private func handleWidthChangeIfNeeded() {
            guard let tableView, !items.isEmpty else { return }
            let newWidth = effectiveWidth()
            guard abs(newWidth - measuredWidth) >= 1 else { return }

            let anchor = captureScrollAnchor()
            recomputeHeights(forWidth: newWidth)
            NSAnimationContext.beginGrouping()
            NSAnimationContext.current.duration = 0
            tableView.noteHeightOfRows(withIndexesChanged: IndexSet(integersIn: 0..<items.count))
            NSAnimationContext.endGrouping()
            if let anchor {
                restoreScrollAnchor(anchor)
            }
        }

        // MARK: - Scroll Anchor Preservation

        private struct ScrollAnchor {
            let entryID: String
            let offsetFromTop: CGFloat
        }

        private func captureScrollAnchor() -> ScrollAnchor? {
            guard let scrollView, let tableView else { return nil }
            let visible = scrollView.contentView.bounds
            // Keep pinned at top if user is already at the top of History.
            guard visible.minY > 2 else { return nil }

            let rows = tableView.rows(in: visible)
            guard rows.length > 0 else { return nil }
            let end = min(rows.location + rows.length, items.count)
            for r in rows.location..<end {
                if case .entry(let entry, _, _) = items[r] {
                    let rowMinY = tableView.rect(ofRow: r).minY
                    return ScrollAnchor(entryID: entry.id, offsetFromTop: rowMinY - visible.minY)
                }
            }
            return nil
        }

        private func restoreScrollAnchor(_ anchor: ScrollAnchor) {
            guard let scrollView, let tableView,
                  let newRow = rowIndexByEntryID[anchor.entryID]
            else { return }
            let rowRect = tableView.rect(ofRow: newRow)
            let targetY = max(0, rowRect.minY - anchor.offsetFromTop)
            let maxY = max(0, tableView.bounds.height - scrollView.contentView.bounds.height)
            scrollView.contentView.scroll(to: NSPoint(x: 0, y: min(targetY, maxY)))
            scrollView.reflectScrolledClipView(scrollView.contentView)
        }

        // MARK: - Hover

        func updateHoverFromMouseLocation() {
            guard let scrollView, let tableView, let window = tableView.window else {
                setHoveredRow(-1)
                return
            }
            let windowPoint = window.mouseLocationOutsideOfEventStream
            let inClip = scrollView.contentView.convert(windowPoint, from: nil)
            guard scrollView.contentView.bounds.contains(inClip) else {
                setHoveredRow(-1)
                return
            }
            let row = tableView.row(at: tableView.convert(windowPoint, from: nil))
            if row >= 0, row < items.count, case .entry = items[row] {
                setHoveredRow(row)
            } else {
                setHoveredRow(-1)
            }
        }

        func setHoveredRow(_ row: Int) {
            guard row != hoveredRow else { return }
            let previous = hoveredRow
            hoveredRow = row
            guard let tableView else { return }
            for r in [previous, row] where r >= 0 && r < tableView.numberOfRows {
                configureCell(at: r)
            }
        }

        // MARK: - Cell Configuration

        private func refreshVisibleCells() {
            guard let tableView else { return }
            let visibleRows = tableView.rows(in: tableView.visibleRect)
            guard visibleRows.length > 0 else { return }
            let end = min(visibleRows.location + visibleRows.length, items.count)
            for row in visibleRows.location..<end {
                configureCell(at: row)
            }
        }

        private func configureCell(at row: Int) {
            guard let tableView,
                  let cell = tableView.view(atColumn: 0, row: row, makeIfNecessary: false) as? HistoryHostingCellView
            else { return }
            cell.host.rootView = content(forRow: row)
        }

        private func content(forRow row: Int) -> AnyView {
            switch items[row] {
            case .header(let day):
                return AnyView(HistoryHeaderContent(day: day).frame(maxHeight: .infinity, alignment: .top))

            case .entry(let entry, let showDivider, let nextEntryID):
                let isSelected = (selectedID == entry.id)
                let nextSelected = (nextEntryID != nil && selectedID == nextEntryID)
                return AnyView(HistoryRowContent(
                    entry: entry,
                    isSelected: isSelected,
                    isWindowKey: isWindowKey,
                    isPlaying: playingID == entry.id,
                    isCopied: copiedID == entry.id,
                    highlights: highlights[entry.id] ?? [],
                    isHovered: row == hoveredRow,
                    hasDivider: showDivider,
                    dividerVisible: !isSelected && !nextSelected,
                    onCopy: { [weak self] in self?.parent.onCopy(entry) },
                    onPlay: { [weak self] in self?.parent.onPlay(entry) },
                    onSave: { [weak self] in self?.parent.onSave(entry) },
                    onShowInFinder: { [weak self] in self?.parent.onShowInFinder(entry) },
                    onDelete: { [weak self] in self?.parent.onDelete(entry) }
                ).frame(maxHeight: .infinity, alignment: .top))
            }
        }

        private func select(entryID: String) {
            guard let tableView else { return }
            // Keep keyboard navigation (↑/↓/Space/Return/Delete/⌘C/⌘S) on the table after a click.
            tableView.window?.makeFirstResponder(tableView)
            selectedID = entryID
            parent.onSelect(entryID)
            refreshVisibleCells()
        }

        private func clickedEntry() -> HistoryEntry? {
            guard let tableView else { return nil }
            let row = tableView.clickedRow
            guard row >= 0, row < items.count, case .entry(let entry, _, _) = items[row] else { return nil }
            return entry
        }

        @objc func handleTableClick() {
            guard let entry = clickedEntry() else { return }
            select(entryID: entry.id)
        }

        @objc func handleTableDoubleClick() {
            guard let entry = clickedEntry() else { return }
            select(entryID: entry.id)
            parent.onCopy(entry)
        }

        // MARK: - Drag

        func tableView(_ tableView: NSTableView, pasteboardWriterForRow row: Int) -> (any NSPasteboardWriting)? {
            guard row >= 0, row < items.count, case .entry(let entry, _, _) = items[row] else { return nil }
            return entry.text as NSString
        }

        func tableView(
            _ tableView: NSTableView,
            draggingSession session: NSDraggingSession,
            willBeginAt screenPoint: NSPoint,
            forRowIndexes rowIndexes: IndexSet
        ) {
            guard let row = rowIndexes.first, row < items.count,
                  case .entry(let entry, let showDivider, _) = items[row]
            else { return }
            setHoveredRow(-1)

            // Lift the tile from exactly where it sits, so the cursor keeps the spot it grabbed.
            var tileRect = HistoryRowContent.contentRect(inRow: tableView.rect(ofRow: row))
            if showDivider { tileRect.size.height -= 1 }
            let snapshot = HistoryRowContent.dragSnapshot(
                entry: entry,
                isSelected: selectedID == entry.id,
                isWindowKey: isWindowKey,
                isPlaying: playingID == entry.id,
                size: tileRect.size,
                appearance: tableView.effectiveAppearance,
                scale: tableView.window?.backingScaleFactor ?? 2
            )
            guard let snapshot else { return }
            session.draggingFormation = .none
            session.enumerateDraggingItems(
                options: .clearNonenumeratedImages,
                for: tableView,
                classes: [NSPasteboardItem.self],
                searchOptions: [:]
            ) { item, _, _ in
                item.setDraggingFrame(tileRect, contents: snapshot)
            }
        }

        // MARK: - Context Menu

        func menuNeedsUpdate(_ menu: NSMenu) {
            menu.removeAllItems()
            guard let entry = clickedEntry() else { return }
            let isPlaying = (playingID == entry.id)
            let specs: [(String, Selector)?] = [
                ("Copy", #selector(menuCopy(_:))),
                (isPlaying ? "Stop Recording" : "Play Recording", #selector(menuPlay(_:))),
                nil,
                ("Save Recording As…", #selector(menuSave(_:))),
                ("Show in Finder", #selector(menuShowInFinder(_:))),
                nil,
                ("Delete", #selector(menuDelete(_:)))
            ]
            for spec in specs {
                guard let (title, action) = spec else {
                    menu.addItem(.separator())
                    continue
                }
                let item = NSMenuItem(title: title, action: action, keyEquivalent: "")
                item.target = self
                item.representedObject = entry
                menu.addItem(item)
            }
        }

        @objc private func menuCopy(_ sender: NSMenuItem) {
            if let entry = sender.representedObject as? HistoryEntry { parent.onCopy(entry) }
        }

        @objc private func menuPlay(_ sender: NSMenuItem) {
            if let entry = sender.representedObject as? HistoryEntry { parent.onPlay(entry) }
        }

        @objc private func menuSave(_ sender: NSMenuItem) {
            if let entry = sender.representedObject as? HistoryEntry { parent.onSave(entry) }
        }

        @objc private func menuShowInFinder(_ sender: NSMenuItem) {
            if let entry = sender.representedObject as? HistoryEntry { parent.onShowInFinder(entry) }
        }

        @objc private func menuDelete(_ sender: NSMenuItem) {
            if let entry = sender.representedObject as? HistoryEntry { parent.onDelete(entry) }
        }

        // MARK: - Keyboard Navigation

        func moveSelection(by delta: Int) {
            guard let tableView, !items.isEmpty else { return }

            if let sel = selectedID, let currentRow = rowIndexByEntryID[sel] {
                var r = currentRow + delta
                while r >= 0 && r < items.count {
                    if case .entry(let entry, _, _) = items[r] {
                        selectAndReveal(entryID: entry.id, row: r)
                        return
                    }
                    r += delta
                }
                return
            }

            // No selection yet: select the first visible entry in the current viewport instead of jumping to top.
            let visible = tableView.rows(in: tableView.visibleRect)
            if visible.length > 0 {
                let start = visible.location
                let end = min(visible.location + visible.length, items.count)
                let range: [Int] = delta >= 0 ? Array(start..<end) : Array((start..<end).reversed())
                for r in range {
                    if case .entry(let entry, _, _) = items[r] {
                        selectAndReveal(entryID: entry.id, row: r)
                        return
                    }
                }
            }

            // Fallback: first or last entry overall.
            let indices: [Int] = delta >= 0 ? Array(items.indices) : Array(items.indices.reversed())
            for r in indices {
                if case .entry(let entry, _, _) = items[r] {
                    selectAndReveal(entryID: entry.id, row: r)
                    return
                }
            }
        }

        private func selectAndReveal(entryID: String, row: Int) {
            guard let tableView else { return }
            selectedID = entryID
            parent.onSelect(entryID)
            refreshVisibleCells()
            let rowRect = tableView.rect(ofRow: row)
            if !tableView.visibleRect.contains(rowRect) {
                tableView.scrollRowToVisible(row)
            }
        }

        func currentSelectedEntry() -> HistoryEntry? {
            guard let sel = selectedID, let row = rowIndexByEntryID[sel],
                  row < items.count,
                  case .entry(let entry, _, _) = items[row]
            else { return nil }
            return entry
        }

        // MARK: - NSTableViewDataSource / Delegate

        func numberOfRows(in tableView: NSTableView) -> Int {
            items.count
        }

        func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
            guard row >= 0, row < cachedHeights.count else { return 32 }
            return cachedHeights[row]
        }

        func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool {
            false
        }

        func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
            guard row >= 0, row < items.count else { return nil }
            let identifier: NSUserInterfaceItemIdentifier
            if case .header = items[row] {
                identifier = Self.headerIdentifier
            } else {
                identifier = Self.entryIdentifier
            }
            let cell = (tableView.makeView(withIdentifier: identifier, owner: nil) as? HistoryHostingCellView)
                ?? HistoryHostingCellView(identifier: identifier)
            cell.host.rootView = content(forRow: row)
            cell.host.interactive = (identifier == Self.entryIdentifier)
            return cell
        }
    }
}

// MARK: - NSTableView Keyboard & Hover Tracking

@MainActor
final class HistoryNSTableView: NSTableView {
    weak var coordinator: HistoryTableView.Coordinator?
    private var hoverTrackingArea: NSTrackingArea?

    override var acceptsFirstResponder: Bool { true }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let hoverTrackingArea { removeTrackingArea(hoverTrackingArea) }
        let area = NSTrackingArea(
            rect: .zero,
            options: [.mouseMoved, .mouseEnteredAndExited, .activeInActiveApp, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        hoverTrackingArea = area
    }

    override func mouseMoved(with event: NSEvent) {
        super.mouseMoved(with: event)
        coordinator?.updateHoverFromMouseLocation()
    }

    override func mouseEntered(with event: NSEvent) {
        super.mouseEntered(with: event)
        coordinator?.updateHoverFromMouseLocation()
    }

    override func mouseExited(with event: NSEvent) {
        super.mouseExited(with: event)
        coordinator?.setHoveredRow(-1)
    }

    override func keyDown(with event: NSEvent) {
        guard let coordinator else {
            super.keyDown(with: event)
            return
        }
        switch event.keyCode {
        case 126: // Up arrow
            coordinator.moveSelection(by: -1)
        case 125: // Down arrow
            coordinator.moveSelection(by: 1)
        case 49: // Space
            if let entry = coordinator.currentSelectedEntry() {
                coordinator.parent.onPlay(entry)
            }
        case 36, 76: // Return / Enter
            if let entry = coordinator.currentSelectedEntry() {
                coordinator.parent.onShowInFinder(entry)
            }
        case 51, 117: // Delete / Forward Delete
            if let entry = coordinator.currentSelectedEntry() {
                coordinator.parent.onDelete(entry)
            }
        default:
            super.keyDown(with: event)
        }
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard window?.firstResponder === self,
              let coordinator,
              let entry = coordinator.currentSelectedEntry(),
              event.modifierFlags.intersection(.deviceIndependentFlagsMask) == .command
        else {
            return super.performKeyEquivalent(with: event)
        }
        switch event.charactersIgnoringModifiers?.lowercased() {
        case "c":
            coordinator.parent.onCopy(entry)
            return true
        case "s":
            coordinator.parent.onSave(entry)
            return true
        default:
            return super.performKeyEquivalent(with: event)
        }
    }
}

// MARK: - Hosting Cell

/// Hosted row that only claims clicks on its Copy / Play / ⋯ buttons. Everything else falls through
/// to the table, which owns selection, double-click copy, the context menu, and tile dragging.
@MainActor
private final class HistoryPassthroughHostingView: NSHostingView<AnyView> {
    var interactive = false

    override func hitTest(_ point: NSPoint) -> NSView? {
        guard interactive else { return nil }
        let local = convert(point, from: superview)
        let fromTop = isFlipped ? local.y : bounds.height - local.y
        // Mirrors HistoryRowContent: 8pt outer + 10pt card padding on the right, 68pt of buttons, 8pt top padding.
        let actionsMaxX = bounds.width - HistoryRowContent.outerPadding - HistoryRowContent.cardPadding
        let actionsMinX = actionsMaxX - HistoryRowContent.actionsWidth - 4
        guard local.x >= actionsMinX, local.x <= actionsMaxX + 4, fromTop >= 4, fromTop <= 34 else { return nil }
        return super.hitTest(point)
    }
}

@MainActor
private final class HistoryHostingCellView: NSTableCellView {
    let host = HistoryPassthroughHostingView(rootView: AnyView(EmptyView()))

    init(identifier: NSUserInterfaceItemIdentifier) {
        // Non-zero seed frame so the autoresized inset host keeps exact 8pt margins.
        super.init(frame: NSRect(x: 0, y: 0, width: 400, height: 40))
        self.identifier = identifier
        // The table owns row heights; the hosted view just fills the cell.
        host.sizingOptions = []
        host.frame = HistoryRowContent.contentRect(inRow: bounds)
        host.autoresizingMask = [.width, .height]
        addSubview(host)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }
}

// MARK: - Row Views (v0.5.2 SwiftUI design)

struct HistoryHeaderContent: View {
    let day: String

    var body: some View {
        Text(day)
            .font(.system(size: 12, weight: .semibold))
            .foregroundStyle(.secondary)
            .padding(.horizontal, 18)
            .padding(.top, 14)
            .padding(.bottom, 6)
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct HistoryRowContent: View {
    let entry: HistoryEntry
    let isSelected: Bool
    let isWindowKey: Bool
    let isPlaying: Bool
    let isCopied: Bool
    var highlights: [Range<Int>] = []
    let isHovered: Bool
    let hasDivider: Bool
    let dividerVisible: Bool
    var isSnapshot: Bool = false
    let onCopy: () -> Void
    let onPlay: () -> Void
    let onSave: () -> Void
    let onShowInFinder: () -> Void
    let onDelete: () -> Void

    /// Same layout with inert state, used only to measure row height off-screen.
    static func measuring(entry: HistoryEntry, hasDivider: Bool) -> HistoryRowContent {
        HistoryRowContent(
            entry: entry, isSelected: false, isWindowKey: true, isPlaying: false, isCopied: false,
            isHovered: false, hasDivider: hasDivider, dividerVisible: true,
            onCopy: {}, onPlay: {}, onSave: {}, onShowInFinder: {}, onDelete: {}
        )
    }

    /// SwiftUI `List` (v0.5.2) inset every row by 8pt leading / 9pt trailing, even with zero row insets.
    static let listLeadingInset: CGFloat = 8
    static let listTrailingInset: CGFloat = 9
    static let listHorizontalInsets: CGFloat = listLeadingInset + listTrailingInset

    static func contentRect(inRow rect: NSRect) -> NSRect {
        NSRect(x: rect.minX + listLeadingInset, y: rect.minY, width: rect.width - listHorizontalInsets, height: rect.height)
    }
    static let outerPadding: CGFloat = 8
    static let cardPadding: CGFloat = 10
    /// Copy (18) + 4 + Play (18) + 4 + More menu (24).
    static let actionsWidth: CGFloat = 68

    /// Opaque image of just this row's tile (no divider, no margins' neighbours) for the drag image.
    @MainActor
    static func dragSnapshot(
        entry: HistoryEntry,
        isSelected: Bool,
        isWindowKey: Bool,
        isPlaying: Bool,
        size: CGSize,
        appearance: NSAppearance,
        scale: CGFloat
    ) -> NSImage? {
        let isDark = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        let view = HistoryRowContent(
            entry: entry, isSelected: isSelected, isWindowKey: isWindowKey, isPlaying: isPlaying, isCopied: false,
            isHovered: true, hasDivider: false, dividerVisible: false, isSnapshot: true,
            onCopy: {}, onPlay: {}, onSave: {}, onShowInFinder: {}, onDelete: {}
        )
        .frame(width: size.width, height: size.height, alignment: .top)
        .environment(\.colorScheme, isDark ? .dark : .light)

        let renderer = ImageRenderer(content: view)
        renderer.scale = scale
        renderer.isOpaque = false
        return renderer.nsImage
    }

    private var isEmphasizedSelection: Bool {
        isSelected && isWindowKey
    }

    private var rowBackground: Color {
        if isSelected {
            return Color(nsColor: isWindowKey ? .selectedContentBackgroundColor : .unemphasizedSelectedContentBackgroundColor)
        }
        return isHovered ? Color.primary.opacity(0.05) : Color.clear
    }

    var body: some View {
        VStack(spacing: 0) {
            row
            if hasDivider {
                Divider()
                    .padding(.horizontal, 18)
                    .opacity(dividerVisible ? 0.45 : 0)
            }
        }
    }

    private var row: some View {
        HStack(alignment: .top, spacing: 12) {
            Text(entry.timeString)
                .font(.system(.body, design: .monospaced))
                .foregroundStyle(isEmphasizedSelection ? Color.white.opacity(0.82) : Color.secondary)
                .frame(width: 48, alignment: .leading)

            Text(highlightedText)
                .lineLimit(4)
                .fixedSize(horizontal: false, vertical: true)
                .foregroundStyle(isEmphasizedSelection ? Color.white : Color.primary)
                .frame(maxWidth: .infinity, alignment: .leading)

            if isSnapshot {
                snapshotActions
            } else {
                actions
            }
        }
        .padding(.horizontal, Self.cardPadding)
        .padding(.vertical, 8)
        .background {
            if isSnapshot {
                // Opaque tile while it floats over other content.
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .fill(Color(nsColor: .windowBackgroundColor))
            }
        }
        .background(
            RoundedRectangle(cornerRadius: 6, style: .continuous)
                .fill(rowBackground)
        )
        .padding(.horizontal, Self.outerPadding)
    }

    /// Transcript with fuzzy-search matches marked like the system Find highlight.
    private var highlightedText: AttributedString {
        var text = AttributedString(entry.text)
        guard !highlights.isEmpty else { return text }
        let count = text.characters.count
        for range in highlights where range.lowerBound >= 0 && range.upperBound <= count {
            let lower = text.characters.index(text.startIndex, offsetBy: range.lowerBound)
            let upper = text.characters.index(lower, offsetBy: range.count)
            text[lower..<upper].backgroundColor = Color(nsColor: .findHighlightColor)
            text[lower..<upper].foregroundColor = .black
        }
        return text
    }

    private var iconColor: Color {
        isEmphasizedSelection ? Color.white : Color.secondary
    }

    /// Static stand-ins for the buttons (ImageRenderer can't draw AppKit-backed menus).
    private var snapshotActions: some View {
        HStack(spacing: 4) {
            Image(systemName: "doc.on.doc").frame(width: 18, height: 18)
            Image(systemName: isPlaying ? "stop.fill" : "play.fill").frame(width: 18, height: 18)
            Image(systemName: "ellipsis").frame(width: 18, height: 18).frame(width: 24)
        }
        .foregroundStyle(iconColor)
    }

    private var actions: some View {
            HStack(spacing: 4) {
                Button(action: onCopy) {
                    Image(systemName: isCopied ? "checkmark" : "doc.on.doc")
                        .frame(width: 18, height: 18)
                }
                .buttonStyle(.borderless)
                .foregroundStyle(isEmphasizedSelection ? Color.white : Color.secondary)
                .help(isCopied ? "Copied" : "Copy (⌘C)")

                Button(action: onPlay) {
                    Image(systemName: isPlaying ? "stop.fill" : "play.fill")
                        .frame(width: 18, height: 18)
                }
                .buttonStyle(.borderless)
                .foregroundStyle(isEmphasizedSelection ? Color.white : Color.secondary)
                .help(isPlaying ? "Stop (Space)" : "Play Recording (Space)")

                Menu {
                    Button("Save Recording As…", action: onSave)
                    Button("Show in Finder", action: onShowInFinder)
                    Divider()
                    Button("Delete", role: .destructive, action: onDelete)
                } label: {
                    Image(systemName: "ellipsis")
                        .frame(width: 18, height: 18)
                }
                .menuStyle(.borderlessButton)
                .menuIndicator(.hidden)
                .foregroundStyle(isEmphasizedSelection ? Color.white : Color.secondary)
                .frame(width: 24)
            }
    }
}
