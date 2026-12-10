import AppKit
import SwiftUI
import YapCore

/// Native AppKit `NSTableView`-backed History list with precomputed cached row heights
/// (`usesAutomaticRowHeights = false`) and pure `NSTableCellView` recycling.
/// Eliminates SwiftUI `List`'s 24pt estimate drift during thumb drags and fast wheel scrolling.
struct HistoryTableView: NSViewRepresentable {
    let items: [HistoryListItem]
    let selectedID: String?
    let isWindowKey: Bool
    let playingID: String?
    let copiedID: String?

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

        private static let headerHeight: CGFloat = 34
        /// Single-line row: 8pt top + one 16pt line + 8pt bottom, matching the v0.5.2 SwiftUI row.
        private static let minEntryHeight: CGFloat = 32
        /// Outer horizontal margins (16) + inner card padding (20) + time (48) + gaps (24) + action buttons (68).
        private static let horizontalChrome: CGFloat = HistoryEntryCellView.horizontalChrome

        var parent: HistoryTableView
        private weak var scrollView: NSScrollView?
        private weak var tableView: HistoryNSTableView?

        private var items: [HistoryListItem] = []
        private var rowIndexByEntryID: [String: Int] = [:]
        private var cachedHeights: [CGFloat] = []
        private var measuredTextWidth: CGFloat = 0

        private var selectedID: String?
        private var isWindowKey: Bool = true
        private var playingID: String?
        private var copiedID: String?
        /// Row under the cursor, tracked once for the whole table so scrolling can't leave stale highlights.
        private var hoveredRow: Int = -1

        /// Off-screen copy of the row's body field, so cached heights match what the cell actually draws.
        private let measuringField = HistoryEntryCellView.makeBodyField()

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
                (tableView.view(atColumn: 0, row: r, makeIfNecessary: false) as? HistoryEntryCellView)?
                    .setHovered(r == hoveredRow)
            }
        }

        func update(from newParent: HistoryTableView, initial: Bool) {
            let itemsChanged = initial || (items != newParent.items)
            let visualStateChanged = initial
                || selectedID != newParent.selectedID
                || isWindowKey != newParent.isWindowKey
                || playingID != newParent.playingID
                || copiedID != newParent.copiedID

            parent = newParent
            selectedID = newParent.selectedID
            isWindowKey = newParent.isWindowKey
            playingID = newParent.playingID
            copiedID = newParent.copiedID

            guard let tableView else { return }

            if itemsChanged {
                let anchor = initial ? nil : captureScrollAnchor()
                items = newParent.items
                rebuildIndex()
                recomputeHeights(forWidth: effectiveTextWidth())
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

        private func effectiveTextWidth() -> CGFloat {
            let viewWidth = scrollView?.contentView.bounds.width ?? tableView?.bounds.width ?? 440
            let effective = viewWidth > 100 ? viewWidth : 440
            return max(80, floor(effective - Self.horizontalChrome))
        }

        private func recomputeHeights(forWidth textWidth: CGFloat) {
            measuredTextWidth = textWidth
            cachedHeights.removeAll(keepingCapacity: true)
            cachedHeights.reserveCapacity(items.count)

            guard let cell = measuringField.cell else { return }
            let bounds = NSRect(x: 0, y: 0, width: textWidth, height: .greatestFiniteMagnitude)
            measuringField.stringValue = Array(repeating: "Xg", count: HistoryEntryCellView.maxPreviewLines)
                .joined(separator: "\n")
            let maxTextHeight = ceil(cell.cellSize(forBounds: bounds).height)

            for item in items {
                switch item {
                case .header:
                    cachedHeights.append(Self.headerHeight)
                case .entry(let entry, _, _):
                    measuringField.stringValue = entry.text
                    let textHeight = min(ceil(cell.cellSize(forBounds: bounds).height), maxTextHeight)
                    // +16 vertical card padding, +1 for the divider slot every entry row reserves.
                    cachedHeights.append(max(Self.minEntryHeight, textHeight + 16) + 1)
                }
            }
        }

        private func handleWidthChangeIfNeeded() {
            guard let tableView, !items.isEmpty else { return }
            let newWidth = effectiveTextWidth()
            guard abs(newWidth - measuredTextWidth) >= 1 else { return }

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

        private func refreshVisibleCells() {
            guard let tableView else { return }
            let visibleRows = tableView.rows(in: tableView.visibleRect)
            guard visibleRows.length > 0 else { return }
            let end = min(visibleRows.location + visibleRows.length, items.count)
            for row in visibleRows.location..<end {
                guard case .entry(let entry, let showDivider, let nextEntryID) = items[row],
                      let cell = tableView.view(atColumn: 0, row: row, makeIfNecessary: false) as? HistoryEntryCellView
                else { continue }
                let isSelected = (selectedID == entry.id)
                let nextSelected = (nextEntryID != nil && selectedID == nextEntryID)
                cell.configure(
                    entry: entry,
                    isSelected: isSelected,
                    isWindowKey: isWindowKey,
                    isPlaying: playingID == entry.id,
                    isCopied: copiedID == entry.id,
                    showDivider: showDivider && !isSelected && !nextSelected
                )
            }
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

        // MARK: - NSTableViewDataSource

        func numberOfRows(in tableView: NSTableView) -> Int {
            items.count
        }

        func tableView(_ tableView: NSTableView, pasteboardWriterForRow row: Int) -> (any NSPasteboardWriting)? {
            guard row >= 0, row < items.count,
                  case .entry(let entry, _, _) = items[row]
            else { return nil }
            return entry.text as NSString
        }

        // MARK: - NSTableViewDelegate

        func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
            guard row >= 0, row < cachedHeights.count else { return Self.minEntryHeight }
            return cachedHeights[row]
        }

        func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool {
            false
        }

        func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
            guard row >= 0, row < items.count else { return nil }
            switch items[row] {
            case .header(let day):
                let cell = (tableView.makeView(withIdentifier: Self.headerIdentifier, owner: nil) as? HistoryHeaderCellView)
                    ?? HistoryHeaderCellView(identifier: Self.headerIdentifier)
                cell.configure(day: day)
                return cell

            case .entry(let entry, let showDivider, let nextEntryID):
                let cell = (tableView.makeView(withIdentifier: Self.entryIdentifier, owner: nil) as? HistoryEntryCellView)
                    ?? HistoryEntryCellView(identifier: Self.entryIdentifier)
                let isSelected = (selectedID == entry.id)
                let nextSelected = (nextEntryID != nil && selectedID == nextEntryID)
                cell.onCopy = { [weak self] e in self?.parent.onCopy(e) }
                cell.onPlay = { [weak self] e in self?.parent.onPlay(e) }
                cell.onMore = { [weak self] e, anchor in self?.showRowMenu(for: e, anchor: anchor) }
                cell.configure(
                    entry: entry,
                    isSelected: isSelected,
                    isWindowKey: isWindowKey,
                    isPlaying: playingID == entry.id,
                    isCopied: copiedID == entry.id,
                    showDivider: showDivider && !isSelected && !nextSelected
                )
                cell.setHovered(row == hoveredRow)
                return cell
            }
        }

        func tableView(
            _ tableView: NSTableView,
            draggingSession session: NSDraggingSession,
            willBeginAt screenPoint: NSPoint,
            forRowIndexes rowIndexes: IndexSet
        ) {
            guard let row = rowIndexes.first, row < items.count,
                  case .entry(let entry, _, _) = items[row],
                  let window = tableView.window
            else { return }
            setHoveredRow(-1)
            let image = HistoryDragPreview.image(for: entry.text, appearance: tableView.effectiveAppearance)
            let cursor = tableView.convert(window.convertPoint(fromScreen: screenPoint), from: nil)
            // Table is flipped: place the compact preview just below-right of the cursor.
            let frame = NSRect(x: cursor.x - 12, y: cursor.y - 10, width: image.size.width, height: image.size.height)
            session.draggingFormation = .none
            session.enumerateDraggingItems(
                options: .clearNonenumeratedImages,
                for: tableView,
                classes: [NSPasteboardItem.self],
                searchOptions: [:]
            ) { item, _, _ in
                item.setDraggingFrame(frame, contents: image)
            }
        }

        @objc func handleTableClick() {
            guard let tableView else { return }
            let row = tableView.clickedRow
            guard row >= 0, row < items.count,
                  case .entry(let entry, _, _) = items[row]
            else { return }
            tableView.window?.makeFirstResponder(tableView)
            selectedID = entry.id
            parent.onSelect(entry.id)
            refreshVisibleCells()
        }

        @objc func handleTableDoubleClick() {
            guard let tableView else { return }
            let row = tableView.clickedRow
            guard row >= 0, row < items.count,
                  case .entry(let entry, _, _) = items[row]
            else { return }
            tableView.window?.makeFirstResponder(tableView)
            selectedID = entry.id
            parent.onSelect(entry.id)
            parent.onCopy(entry)
            refreshVisibleCells()
        }

        // MARK: - Row & Context Menus

        private func showRowMenu(for entry: HistoryEntry, anchor: NSView) {
            let menu = buildMenu(for: entry, includeCopyAndPlay: false)
            menu.popUp(positioning: nil, at: NSPoint(x: 0, y: anchor.bounds.height + 2), in: anchor)
        }

        func menuNeedsUpdate(_ menu: NSMenu) {
            menu.removeAllItems()
            guard let tableView else { return }
            let row = tableView.clickedRow
            guard row >= 0, row < items.count,
                  case .entry(let entry, _, _) = items[row]
            else { return }
            let built = buildMenu(for: entry, includeCopyAndPlay: true)
            for item in built.items {
                built.removeItem(item)
                menu.addItem(item)
            }
        }

        private func buildMenu(for entry: HistoryEntry, includeCopyAndPlay: Bool) -> NSMenu {
            let menu = NSMenu()
            if includeCopyAndPlay {
                let copy = NSMenuItem(title: "Copy", action: #selector(menuCopy(_:)), keyEquivalent: "")
                copy.target = self
                copy.representedObject = entry
                menu.addItem(copy)

                let isPlaying = (playingID == entry.id)
                let play = NSMenuItem(title: isPlaying ? "Stop Recording" : "Play Recording", action: #selector(menuPlay(_:)), keyEquivalent: "")
                play.target = self
                play.representedObject = entry
                menu.addItem(play)

                menu.addItem(.separator())
            }

            let save = NSMenuItem(title: "Save Recording As…", action: #selector(menuSave(_:)), keyEquivalent: "")
            save.target = self
            save.representedObject = entry
            menu.addItem(save)

            let finder = NSMenuItem(title: "Show in Finder", action: #selector(menuShowInFinder(_:)), keyEquivalent: "")
            finder.target = self
            finder.representedObject = entry
            menu.addItem(finder)

            menu.addItem(.separator())

            let del = NSMenuItem(title: "Delete", action: #selector(menuDelete(_:)), keyEquivalent: "")
            del.target = self
            del.representedObject = entry
            menu.addItem(del)

            return menu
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
    }
}

// MARK: - NSTableView Keyboard Handling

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

// MARK: - Reusable Header Cell

@MainActor
private final class HistoryHeaderCellView: NSTableCellView {
    private let titleField = NSTextField(labelWithString: "")

    init(identifier: NSUserInterfaceItemIdentifier) {
        super.init(frame: .zero)
        self.identifier = identifier
        titleField.font = NSFont.systemFont(ofSize: 12, weight: .semibold)
        titleField.textColor = .secondaryLabelColor
        titleField.lineBreakMode = .byTruncatingTail
        titleField.translatesAutoresizingMaskIntoConstraints = false
        addSubview(titleField)
        NSLayoutConstraint.activate([
            titleField.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 18),
            titleField.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -18),
            titleField.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -6)
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    func configure(day: String) {
        titleField.stringValue = day
    }
}

// MARK: - Reusable Entry Cell

@MainActor
final class HistoryEntryCellView: NSTableCellView {
    static let maxPreviewLines = 4
    /// Card margins (8+8) + card padding (10+10) + time (48) + gaps (12+12) + actions (3×20 + 2×4).
    static let horizontalChrome: CGFloat = 176

    static func makeBodyField() -> NSTextField {
        let field = NSTextField(wrappingLabelWithString: "")
        field.font = NSFont.systemFont(ofSize: NSFont.systemFontSize)
        field.lineBreakMode = .byWordWrapping
        field.maximumNumberOfLines = 0
        field.cell?.wraps = true
        field.cell?.truncatesLastVisibleLine = true
        return field
    }

    private let cardView = NSView()
    private let timeField = NSTextField(labelWithString: "")
    private let bodyField = HistoryEntryCellView.makeBodyField()
    private let copyButton = NSButton()
    private let playButton = NSButton()
    private let moreButton = NSButton()
    private let dividerView = NSView()

    private var currentEntry: HistoryEntry?
    private var isSelectedRow = false
    private var isWindowKeyRow = true
    private var isHoveredRow = false

    var onCopy: ((HistoryEntry) -> Void)?
    var onPlay: ((HistoryEntry) -> Void)?
    var onMore: ((HistoryEntry, NSView) -> Void)?

    init(identifier: NSUserInterfaceItemIdentifier) {
        super.init(frame: .zero)
        self.identifier = identifier

        cardView.wantsLayer = true
        cardView.layer?.cornerRadius = 6
        cardView.layer?.cornerCurve = .continuous
        cardView.translatesAutoresizingMaskIntoConstraints = false
        addSubview(cardView)

        timeField.font = NSFont.monospacedSystemFont(ofSize: NSFont.systemFontSize, weight: .regular)
        timeField.lineBreakMode = .byClipping
        timeField.translatesAutoresizingMaskIntoConstraints = false
        cardView.addSubview(timeField)

        bodyField.maximumNumberOfLines = Self.maxPreviewLines
        bodyField.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        bodyField.setContentCompressionResistancePriority(.defaultLow, for: .vertical)
        bodyField.setContentHuggingPriority(.defaultLow, for: .horizontal)
        bodyField.setContentHuggingPriority(.defaultLow, for: .vertical)
        bodyField.translatesAutoresizingMaskIntoConstraints = false
        cardView.addSubview(bodyField)

        configureIconButton(copyButton, symbol: "doc.on.doc", action: #selector(handleCopy))
        configureIconButton(playButton, symbol: "play.fill", action: #selector(handlePlay))
        configureIconButton(moreButton, symbol: "ellipsis", action: #selector(handleMore))
        moreButton.toolTip = "More actions"

        let actionsStack = NSStackView(views: [copyButton, playButton, moreButton])
        actionsStack.orientation = .horizontal
        actionsStack.spacing = 4
        actionsStack.alignment = .centerY
        actionsStack.setContentHuggingPriority(.required, for: .horizontal)
        actionsStack.setContentCompressionResistancePriority(.required, for: .horizontal)
        actionsStack.translatesAutoresizingMaskIntoConstraints = false
        cardView.addSubview(actionsStack)

        dividerView.wantsLayer = true
        dividerView.translatesAutoresizingMaskIntoConstraints = false
        addSubview(dividerView)

        NSLayoutConstraint.activate([
            cardView.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 8),
            cardView.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -8),
            cardView.topAnchor.constraint(equalTo: topAnchor),
            cardView.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -1),

            timeField.leadingAnchor.constraint(equalTo: cardView.leadingAnchor, constant: 10),
            timeField.topAnchor.constraint(equalTo: cardView.topAnchor, constant: 8),
            timeField.widthAnchor.constraint(equalToConstant: 48),

            bodyField.leadingAnchor.constraint(equalTo: timeField.trailingAnchor, constant: 12),
            bodyField.topAnchor.constraint(equalTo: cardView.topAnchor, constant: 8),
            bodyField.trailingAnchor.constraint(equalTo: actionsStack.leadingAnchor, constant: -12),
            bodyField.bottomAnchor.constraint(equalTo: cardView.bottomAnchor, constant: -8).withPriority(.defaultHigh),

            actionsStack.trailingAnchor.constraint(equalTo: cardView.trailingAnchor, constant: -10),
            actionsStack.topAnchor.constraint(equalTo: cardView.topAnchor, constant: 7),

            copyButton.widthAnchor.constraint(equalToConstant: 20),
            copyButton.heightAnchor.constraint(equalToConstant: 20),
            playButton.widthAnchor.constraint(equalToConstant: 20),
            playButton.heightAnchor.constraint(equalToConstant: 20),
            moreButton.widthAnchor.constraint(equalToConstant: 20),
            moreButton.heightAnchor.constraint(equalToConstant: 20),

            dividerView.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 18),
            dividerView.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -18),
            dividerView.bottomAnchor.constraint(equalTo: bottomAnchor),
            dividerView.heightAnchor.constraint(equalToConstant: 1)
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    private func configureIconButton(_ button: NSButton, symbol: String, action: Selector) {
        button.isBordered = false
        button.bezelStyle = .regularSquare
        button.imagePosition = .imageOnly
        button.symbolConfiguration = NSImage.SymbolConfiguration(pointSize: NSFont.systemFontSize, weight: .regular)
        button.image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil)
        button.target = self
        button.action = action
        button.translatesAutoresizingMaskIntoConstraints = false
    }

    override func prepareForReuse() {
        super.prepareForReuse()
        isHoveredRow = false
        currentEntry = nil
    }

    func setHovered(_ hovered: Bool) {
        guard hovered != isHoveredRow else { return }
        isHoveredRow = hovered
        updateColors()
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateColors()
    }

    func configure(
        entry: HistoryEntry,
        isSelected: Bool,
        isWindowKey: Bool,
        isPlaying: Bool,
        isCopied: Bool,
        showDivider: Bool
    ) {
        currentEntry = entry
        isSelectedRow = isSelected
        isWindowKeyRow = isWindowKey

        timeField.stringValue = entry.timeString
        bodyField.stringValue = entry.text

        copyButton.image = NSImage(
            systemSymbolName: isCopied ? "checkmark" : "doc.on.doc",
            accessibilityDescription: isCopied ? "Copied" : "Copy"
        )
        copyButton.toolTip = isCopied ? "Copied" : "Copy (⌘C)"

        playButton.image = NSImage(
            systemSymbolName: isPlaying ? "stop.fill" : "play.fill",
            accessibilityDescription: isPlaying ? "Stop" : "Play Recording"
        )
        playButton.toolTip = isPlaying ? "Stop (Space)" : "Play Recording (Space)"

        dividerView.isHidden = !showDivider
        updateColors()
    }

    private func updateColors() {
        let emphasized = isSelectedRow && isWindowKeyRow
        effectiveAppearance.performAsCurrentDrawingAppearance {
            if isSelectedRow {
                let bg = isWindowKeyRow ? NSColor.selectedContentBackgroundColor : NSColor.unemphasizedSelectedContentBackgroundColor
                cardView.layer?.backgroundColor = bg.cgColor
            } else if isHoveredRow {
                cardView.layer?.backgroundColor = NSColor.labelColor.withAlphaComponent(0.05).cgColor
            } else {
                cardView.layer?.backgroundColor = NSColor.clear.cgColor
            }

            dividerView.layer?.backgroundColor = NSColor.separatorColor.withAlphaComponent(0.45).cgColor
        }

        timeField.textColor = emphasized ? NSColor.white.withAlphaComponent(0.82) : .secondaryLabelColor
        bodyField.textColor = emphasized ? .white : .labelColor

        let iconTint: NSColor = emphasized ? .white : .secondaryLabelColor
        copyButton.contentTintColor = iconTint
        playButton.contentTintColor = iconTint
        moreButton.contentTintColor = iconTint
    }

    @objc private func handleCopy() {
        if let entry = currentEntry { onCopy?(entry) }
    }

    @objc private func handlePlay() {
        if let entry = currentEntry { onPlay?(entry) }
    }

    @objc private func handleMore() {
        if let entry = currentEntry { onMore?(entry, moreButton) }
    }
}

private extension NSLayoutConstraint {
    func withPriority(_ priority: NSLayoutConstraint.Priority) -> NSLayoutConstraint {
        self.priority = priority
        return self
    }
}

// MARK: - Drag Preview

/// Compact drag image matching the v0.5.2 SwiftUI preview: quote icon + up to two lines of text
/// on a rounded window-background card with a hairline border (instead of a snapshot of the whole row).
@MainActor
enum HistoryDragPreview {
    private static let maxWidth: CGFloat = 260
    private static let hPad: CGFloat = 10
    private static let vPad: CGFloat = 6
    private static let gap: CGFloat = 6

    static func image(for text: String, appearance: NSAppearance) -> NSImage {
        let font = NSFont.preferredFont(forTextStyle: .callout)
        let paragraph = NSMutableParagraphStyle()
        paragraph.lineBreakMode = .byWordWrapping
        let attrs: [NSAttributedString.Key: Any] = [
            .font: font,
            .foregroundColor: NSColor.labelColor,
            .paragraphStyle: paragraph
        ]

        let iconConfig = NSImage.SymbolConfiguration(pointSize: 11, weight: .semibold)
            .applying(NSImage.SymbolConfiguration(paletteColors: [.secondaryLabelColor]))
        let icon = NSImage(systemSymbolName: "text.quote", accessibilityDescription: nil)?
            .withSymbolConfiguration(iconConfig)
        let iconSize = icon?.size ?? .zero

        let lineHeight = ceil(NSLayoutManager().defaultLineHeight(for: font))
        let maxTextWidth = maxWidth - hPad * 2 - iconSize.width - gap
        let options: NSString.DrawingOptions = [.usesLineFragmentOrigin, .truncatesLastVisibleLine]
        let measured = (text as NSString).boundingRect(
            with: NSSize(width: maxTextWidth, height: lineHeight * 2),
            options: options,
            attributes: attrs
        )
        let textSize = NSSize(width: min(maxTextWidth, ceil(measured.width)), height: min(lineHeight * 2, ceil(measured.height)))
        let contentHeight = max(textSize.height, iconSize.height)
        let size = NSSize(
            width: ceil(hPad * 2 + iconSize.width + gap + textSize.width),
            height: ceil(vPad * 2 + contentHeight)
        )

        return NSImage(size: size, flipped: true) { rect in
            appearance.performAsCurrentDrawingAppearance {
                let card = NSBezierPath(roundedRect: rect.insetBy(dx: 0.5, dy: 0.5), xRadius: 8, yRadius: 8)
                NSColor.windowBackgroundColor.setFill()
                card.fill()
                NSColor.labelColor.withAlphaComponent(0.16).setStroke()
                card.lineWidth = 1
                card.stroke()

                if let icon {
                    let iconRect = NSRect(
                        x: hPad,
                        y: vPad + (contentHeight - iconSize.height) / 2,
                        width: iconSize.width,
                        height: iconSize.height
                    )
                    icon.draw(in: iconRect, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
                }
                let textRect = NSRect(
                    x: hPad + iconSize.width + gap,
                    y: vPad + (contentHeight - textSize.height) / 2,
                    width: textSize.width,
                    height: textSize.height
                )
                (text as NSString).draw(with: textRect, options: options, attributes: attrs)
            }
            return true
        }
    }
}
