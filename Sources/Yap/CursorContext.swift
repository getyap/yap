import AppKit
import ApplicationServices

/// The text on either side of the cursor in the focused app, and where that cursor was.
struct CursorContext: @unchecked Sendable {
    /// `nil` when the app doesn't say.
    let before: String?
    let after: String?
    private let element: AXUIElement
    private let selection: CFRange

    /// Reads up to 16 UTF-16 units before the cursor and 4 after it. The focused app answers these
    /// questions on its main thread, so this doesn't make Yap's wait for it.
    @MainActor
    static func reading() -> Task<CursorContext?, Never> {
        // In Yap's own windows, AppKit answers on the calling thread, which has to be the main one.
        if NSApp.isActive { return Task { @MainActor in read() } }
        return Task.detached(priority: .userInitiated) { read() }
    }

    /// Whether the cursor is still where it was. Two questions instead of the five that reading takes.
    @MainActor
    func isCurrent() async -> Bool {
        if NSApp.isActive { return isUnmoved() }
        return await Task.detached(priority: .userInitiated) { isUnmoved() }.value
    }

    private func isUnmoved() -> Bool {
        guard let focused = Self.focusedElement(), CFEqual(focused, element), let now = Self.selection(in: focused) else { return false }
        return now.location == selection.location && now.length == selection.length
    }

    private static func focusedElement() -> AXUIElement? {
        var focused: CFTypeRef?
        guard AXUIElementCopyAttributeValue(AXUIElementCreateSystemWide(), kAXFocusedUIElementAttribute as CFString, &focused) == .success,
              let focused, CFGetTypeID(focused) == AXUIElementGetTypeID()
        else { return nil }
        return (focused as! AXUIElement)
    }

    private static func selection(in element: AXUIElement) -> CFRange? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, kAXSelectedTextRangeAttribute as CFString, &value) == .success,
              let value, CFGetTypeID(value) == AXValueGetTypeID()
        else { return nil }
        var range = CFRange(location: 0, length: 0)
        guard AXValueGetValue(value as! AXValue, .cfRange, &range), range.location >= 0 else { return nil }
        return range
    }

    private static func read() -> CursorContext? {
        guard let element = focusedElement(), let selection = selection(in: element) else { return nil }

        func context(_ before: String?, _ after: String?) -> CursorContext {
            CursorContext(before: before, after: after, element: element, selection: selection)
        }

        var numCharsRef: CFTypeRef?
        let totalChars: Int? = {
            if AXUIElementCopyAttributeValue(element, kAXNumberOfCharactersAttribute as CFString, &numCharsRef) == .success,
               let n = numCharsRef as? NSNumber {
                return n.intValue
            }
            return nil
        }()

        let beforeStart = max(0, selection.location - 16)
        let beforeLen = selection.location - beforeStart
        let afterStart = selection.location + max(0, selection.length)
        let afterLen: Int = {
            if let total = totalChars {
                return max(0, min(4, total - afterStart))
            }
            return 4
        }()

        // Fast path: parameterized AXStringForRange avoids copying giant documents.
        func readRange(loc: Int, len: Int) -> String? {
            guard len > 0 else { return "" }
            var r = CFRange(location: loc, length: len)
            guard let val = AXValueCreate(.cfRange, &r) else { return nil }
            var strRef: CFTypeRef?
            let err = AXUIElementCopyParameterizedAttributeValue(
                element,
                kAXStringForRangeParameterizedAttribute as CFString,
                val,
                &strRef
            )
            if err == .success, let s = strRef as? String {
                return s
            }
            return nil
        }

        let paramBefore = readRange(loc: beforeStart, len: beforeLen)
        let paramAfter = readRange(loc: afterStart, len: afterLen)
        if paramBefore != nil || paramAfter != nil {
            return context(paramBefore, paramAfter)
        }

        // Fallback: read AXValue string directly when small enough.
        var valueRef: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, kAXValueAttribute as CFString, &valueRef) == .success,
              let fullStr = valueRef as? NSString
        else { return nil }

        let len = fullStr.length
        guard selection.location <= len else { return nil }
        let clampedBefore = min(beforeLen, selection.location)
        let beforeStr = clampedBefore > 0
            ? fullStr.substring(with: NSRange(location: selection.location - clampedBefore, length: clampedBefore))
            : ""
        let clampedAfterStart = min(afterStart, len)
        let clampedAfterLen = max(0, min(4, len - clampedAfterStart))
        let afterStr = clampedAfterLen > 0
            ? fullStr.substring(with: NSRange(location: clampedAfterStart, length: clampedAfterLen))
            : ""
        return context(beforeStr, afterStr)
    }
}
