import Foundation

/// Adjusts spacing and sentence-initial capitalization based on surrounding text around the caret.
public enum TextContextFormatter {
    private static let openingDelimiters: Set<Character> = ["(", "[", "{", "\"", "'", "“", "‘", "`", "/", "-", "–", "—"]
    private static let closingPunctuation: Set<Character> = [".", ",", ";", ":", "!", "?", ")", "]", "}", "\"", "'", "”", "’", "%"]
    private static let sentenceEnders: Set<Character> = [".", "!", "?", "\n", "\r"]
    private static let preservedFirstWords: Set<String> = ["I", "I'm", "I've", "I'll", "I'd", "I’m", "I’ve", "I’ll", "I’d"]

    /// Formats `transcript` given the snippet immediately before and after the cursor.
    /// When both `beforeCursor` and `afterCursor` are `nil`, returns `transcript` unchanged.
    public static func format(
        _ transcript: String,
        beforeCursor: String?,
        afterCursor: String?
    ) -> String {
        guard !transcript.isEmpty else { return transcript }
        var out = transcript

        // 1. Mid-sentence lowercasing when inserting after non-sentence-ending text.
        if let before = beforeCursor, isMidSentence(before) {
            out = lowercaseSentenceInitialWord(out)
        }

        // 2. Leading space when text immediately precedes the caret without whitespace or an opening delimiter.
        if let before = beforeCursor, let last = before.last {
            let needsLeadingSpace = !last.isWhitespace
                && !openingDelimiters.contains(last)
                && !(out.first.map { closingPunctuation.contains($0) || $0.isWhitespace } ?? false)
            if needsLeadingSpace {
                out = " " + out
            }
        }

        // 3. Trailing space when text immediately follows the caret without whitespace or closing punctuation.
        if let after = afterCursor, let next = after.first {
            let needsTrailingSpace = !next.isWhitespace
                && !closingPunctuation.contains(next)
                && !(out.last?.isWhitespace ?? false)
            if needsTrailingSpace {
                out += " "
            }
        }

        return out
    }

    private static func isMidSentence(_ before: String) -> Bool {
        // Walk backward past spaces/tabs (not newlines) to find the last meaningful character.
        for ch in before.reversed() {
            if ch == "\n" || ch == "\r" {
                return false
            }
            if ch.isWhitespace {
                continue
            }
            return !sentenceEnders.contains(ch)
        }
        // Empty or only spaces since start of field.
        return false
    }

    private static func lowercaseSentenceInitialWord(_ text: String) -> String {
        guard let first = text.first, first.isUppercase else { return text }

        // Extract the leading word token (letters + apostrophes).
        let wordEnd = text.firstIndex(where: { !($0.isLetter || $0 == "'" || $0 == "’") }) ?? text.endIndex
        let firstWord = String(text[..<wordEnd])

        // Keep "I", "I'm", etc. capitalized.
        if preservedFirstWords.contains(firstWord) {
            return text
        }

        // Keep all-caps acronyms (API, URL, HTTP) and camelCase/PascalCase identifiers (MacOS, iPhone, GitHub).
        let letters = firstWord.filter(\.isLetter)
        if letters.count >= 2 {
            let tail = letters.dropFirst()
            if tail.contains(where: \.isUppercase) {
                return text
            }
        }

        // Lowercase only the first character.
        let restStart = text.index(after: text.startIndex)
        return first.lowercased() + text[restStart...]
    }
}
