// Ported from anomalyco/hex (MIT License): https://github.com/anomalyco/hex
// Lossless byte-level atomization: ASCII punctuation remains on its word; CJK
// scalars and full-width punctuation are individual atoms; dashes belong to the
// preceding atom's separator; URLs, emails and leading `--` flags are opaque.
import Foundation

public struct CleanupAtom: Equatable, Sendable {
    public let core: String
    public let trailingSep: String

    public init(core: String, trailingSep: String) {
        self.core = core
        self.trailingSep = trailingSep
    }
}

public struct CleanupAtoms: Equatable, Sendable {
    public let leading: String
    public let items: [CleanupAtom]

    public static func isCJK(_ scalar: UnicodeScalar) -> Bool {
        switch scalar.value {
        case 0x3400...0x4DBF,
             0x4E00...0x9FFF,
             0xF900...0xFAFF,
             0x20000...0x323AF,
             0x3000...0x303F,
             0xFF01...0xFF60,
             0xFFE0...0xFFEE:
            return true
        default:
            return false
        }
    }

    public static func isCJK(_ ch: Character) -> Bool {
        ch.unicodeScalars.count == 1 && isCJK(ch.unicodeScalars.first!)
    }

    private static func isDash(_ scalar: UnicodeScalar) -> Bool {
        scalar.value == 0x2014 || scalar.value == 0x2013
    }

    private static func isWhitespace(_ scalar: UnicodeScalar) -> Bool {
        scalar.properties.isWhitespace
    }

    public init(_ text: String) {
        let scalars = text.unicodeScalars
        var pos = scalars.startIndex
        while pos < scalars.endIndex && Self.isWhitespace(scalars[pos]) {
            pos = scalars.index(after: pos)
        }
        leading = String(scalars[scalars.startIndex..<pos])
        var out: [CleanupAtom] = []

        func startsWithDoubleDash(_ idx: String.UnicodeScalarView.Index) -> Bool {
            guard idx < scalars.endIndex, scalars[idx] == "-" else { return false }
            let next = scalars.index(after: idx)
            return next < scalars.endIndex && scalars[next] == "-"
        }

        while pos < scalars.endIndex {
            let start = pos
            var end = pos
            while end < scalars.endIndex && !Self.isWhitespace(scalars[end]) {
                end = scalars.index(after: end)
            }
            let token = String(scalars[pos..<end])
            let opaque = token.contains("://") || token.contains("@") || token.hasPrefix("--")
            if opaque {
                pos = end
            } else {
                let first = scalars[pos]
                pos = scalars.index(after: pos)
                if !Self.isCJK(first) {
                    while pos < end {
                        let sc = scalars[pos]
                        if Self.isCJK(sc) || Self.isDash(sc) || startsWithDoubleDash(pos) {
                            break
                        }
                        pos = scalars.index(after: pos)
                    }
                }
            }
            let coreEnd = pos
            while pos < scalars.endIndex {
                let sc = scalars[pos]
                if Self.isWhitespace(sc) || Self.isDash(sc) {
                    pos = scalars.index(after: pos)
                } else if startsWithDoubleDash(pos) && pos == coreEnd {
                    pos = scalars.index(pos, offsetBy: 2)
                } else {
                    break
                }
            }
            out.append(CleanupAtom(
                core: String(scalars[start..<coreEnd]),
                trailingSep: String(scalars[coreEnd..<pos])
            ))
        }
        items = out
    }

    public func modelWords() -> [String] {
        items.map { atom in
            var trimmed = atom.trailingSep
            while let last = trimmed.unicodeScalars.last, Self.isWhitespace(last) {
                trimmed.unicodeScalars.removeLast()
            }
            return atom.core + trimmed
        }
    }
}
