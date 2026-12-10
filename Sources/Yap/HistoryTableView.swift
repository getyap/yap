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

        private static let bodyFont = NSFont.systemFont(ofSize: NSFont.systemFontSize)
        private static let maxPreviewLines: Int = 4
        private static let headerHeight: CGFloat = 34
        private static let minEntryHeight: CGFloat = 36
        /// Outer horizontal margins (16) + inner card padding (20) + time (48) + gaps (24) + action buttons (68).
        private static let horizontalChrome: CGFloat = 176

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

        private let lineHeight: CGFloat

        init(parent: HistoryTableView) {
            self.parent = parent
            let lm = NSLayoutManager()
            self.lineHeight = ceil(lm.defaultLineHeight(for: Self.bodyFont))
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
        }

        @objc private func handleContentViewFrameChanged() {
            handleWidthChangeIfNeeded()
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

            let maxTextHeight = lineHeight * CGFloat(Self.maxPreviewLines)
            let attrs: [NSAttributedString.Key: Any] = [.font: Self.bodyFont]
            let constraint = NSSize(width: textWidth, height: maxTextHeight)

            for item in items {
                switch item {
                case .header:
                    cachedHeights.append(Self.headerHeight)
                case .entry(let entry, let showDivider, _):
                    let rect = (entry.text as NSString).boundingRect(
                        with: constraint,
                        options: [.usesLineFragmentOrigin, .usesFontLeading],
                        attributes: attrs
                    )
                    let clampedText = min(ceil(rect.height), maxTextHeight)
                    let rowHeight = max(Self.minEntryHeight, clampedText + 16) + (showDivider ? 1 : 0)
                    cachedHeights.append(rowHeight)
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
                return cell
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

    override var acceptsFirstResponder: Bool { true }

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
private final class HistoryEntryCellView: NSTableCellView {
    private let cardView = NSView()
    private let timeField = NSTextField(labelWithString: "")
    private let bodyField = NSTextField(wrappingLabelWithString: "")
    private let copyButton = NSButton()
    private let playButton = NSButton()
    private let moreButton = NSButton()
    private let dividerView = NSView()

    private var currentEntry: HistoryEntry?
    private var isSelectedRow = false
    private var isWindowKeyRow = true
    private var isHoveredRow = false
    private var hoverTrackingArea: NSTrackingArea?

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

        bodyField.font = NSFont.systemFont(ofSize: NSFont.systemFontSize)
        bodyField.maximumNumberOfLines = 4
        bodyField.lineBreakMode = .byTruncatingTail
        bodyField.cell?.truncatesLastVisibleLine = true
        bodyField.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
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
            bodyField.bottomAnchor.constraint(lessThanOrEqualTo: cardView.bottomAnchor, constant: -8),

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

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let existing = hoverTrackingArea {
            removeTrackingArea(existing)
        }
        let area = NSTrackingArea(
            rect: .zero,
            options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        hoverTrackingArea = area
    }

    override func mouseEntered(with event: NSEvent) {
        if !isHoveredRow {
            isHoveredRow = true
            updateColors()
        }
    }

    override func mouseExited(with event: NSEvent) {
        if isHoveredRow {
            isHoveredRow = false
            updateColors()
        }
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
