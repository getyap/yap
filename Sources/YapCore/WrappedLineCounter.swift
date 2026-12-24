import CoreText
import Foundation

/// Counts how many visual lines a text wraps to, up to a limit, for fixed-height list rows.
/// Summing glyph advances settles most transcripts (clearly one line, or clearly past the limit)
/// without typesetting; everything near a boundary goes through CoreText's line breaker.
public struct WrappedLineCounter {
    private let attributes: [NSAttributedString.Key: Any]
    /// Advance per printable ASCII byte, or nil if the font can't map them all.
    private let advances: [Double]?
    private let spaceAdvance: Double

    /// Kerning and optical tracking shift real widths by a couple of percent; 10% is a safe margin.
    private static let shrink = 0.9
    private static let stretch = 1.1
    private static let prefixLength = 2_000

    public init(font: CTFont) {
        attributes = [NSAttributedString.Key(kCTFontAttributeName as String): font]
        let characters = (UInt16(0)..<128).map { max($0, 0x20) == 0x7F ? 0x20 : max($0, 0x20) }
        var glyphs = [CGGlyph](repeating: 0, count: characters.count)
        var sizes = [CGSize](repeating: .zero, count: characters.count)
        let mapped = CTFontGetGlyphsForCharacters(font, characters, &glyphs, characters.count)
        CTFontGetAdvancesForGlyphs(font, .horizontal, glyphs, &sizes, glyphs.count)
        advances = mapped ? sizes.map { Double($0.width) } : nil
        spaceAdvance = Double(sizes[0x20].width)
    }

    public func count(_ text: String, maxWidth: Double, limit: Int) -> Int {
        estimate(text, maxWidth: maxWidth, limit: limit) ?? typeset(text, maxWidth: maxWidth, limit: limit)
    }

    /// The line count when it is certain from glyph widths alone, otherwise nil.
    func estimate(_ text: String, maxWidth: Double, limit: Int) -> Int? {
        guard let advances else { return nil }
        // Wider than `limit - 1` full lines (each may also hang a trailing space): at least `limit` lines.
        let certainlyFull = Double(limit - 1) * (maxWidth + spaceAdvance) / Self.shrink
        var width = 0.0
        var previous: UInt8 = 0
        for byte in text.utf8 {
            guard byte >= 0x20, byte < 0x7F else { return nil }
            // Runs of spaces can hang past the line end, so they don't count toward filling it.
            if byte == 0x20 && previous == 0x20 { return nil }
            width += advances[Int(byte)]
            if width > certainlyFull { return limit }
            previous = byte
        }
        return width * Self.stretch <= maxWidth ? 1 : nil
    }

    func typeset(_ text: String, maxWidth: Double, limit: Int) -> Int {
        let string = text as NSString
        // Breaks are found left to right, so a prefix settles long texts as long as the last
        // line starts well before the cut.
        if string.length > Self.prefixLength {
            let (lines, end) = breakLines(string.substring(to: Self.prefixLength), maxWidth: maxWidth, limit: limit)
            if lines == limit && end < Self.prefixLength - 200 { return limit }
        }
        return max(1, breakLines(text, maxWidth: maxWidth, limit: limit).lines)
    }

    private func breakLines(_ text: String, maxWidth: Double, limit: Int) -> (lines: Int, end: Int) {
        let string = NSAttributedString(string: text, attributes: attributes)
        let typesetter = CTTypesetterCreateWithAttributedString(string)
        var index = 0
        var lines = 0
        while index < string.length && lines < limit {
            let step = CTTypesetterSuggestLineBreak(typesetter, index, maxWidth)
            if step <= 0 { break }
            index += step
            lines += 1
        }
        return (lines, index)
    }
}
