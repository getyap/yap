/// Adjusts spacing and sentence-initial capitalization based on surrounding text around the caret.
/// When both `before_cursor` and `after_cursor` are `None`, returns `transcript` unchanged.
pub fn format(
    transcript: &str,
    before_cursor: Option<&str>,
    after_cursor: Option<&str>,
) -> String {
    if transcript.is_empty() {
        return String::new();
    }
    let mut out = transcript.to_string();

    // 1. Mid-sentence lowercasing when inserting after non-sentence-ending text.
    if let Some(before) = before_cursor {
        if is_mid_sentence(before) {
            out = lowercase_sentence_initial_word(&out);
        }
    }

    // 2. Leading space when text immediately precedes the caret without whitespace or an opening delimiter.
    if let Some(before) = before_cursor {
        if let Some(last) = before.chars().next_back() {
            let starts_closing_or_ws = out
                .chars()
                .next()
                .map(|c| is_closing_punctuation(c) || c.is_whitespace())
                .unwrap_or(false);
            let needs_leading_space =
                !last.is_whitespace() && !is_opening_delimiter(last) && !starts_closing_or_ws;
            if needs_leading_space {
                out.insert(0, ' ');
            }
        }
    }

    // 3. Trailing space when text immediately follows the caret without whitespace or closing punctuation.
    if let Some(after) = after_cursor {
        if let Some(next) = after.chars().next() {
            let ends_ws = out
                .chars()
                .next_back()
                .map(char::is_whitespace)
                .unwrap_or(false);
            let needs_trailing_space =
                !next.is_whitespace() && !is_closing_punctuation(next) && !ends_ws;
            if needs_trailing_space {
                out.push(' ');
            }
        }
    }

    out
}

fn is_opening_delimiter(ch: char) -> bool {
    matches!(
        ch,
        '(' | '[' | '{' | '"' | '\'' | '\u{201C}' | '\u{2018}' | '`' | '/' | '-' | '\u{2013}' | '\u{2014}'
    )
}

fn is_closing_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '"' | '\'' | '\u{201D}' | '\u{2019}' | '%'
    )
}

fn is_sentence_ender(ch: char) -> bool {
    matches!(ch, '.' | '!' | '?' | '\n' | '\r')
}

fn is_preserved_first_word(word: &str) -> bool {
    matches!(
        word,
        "I" | "I'm" | "I've" | "I'll" | "I'd" | "I\u{2019}m" | "I\u{2019}ve" | "I\u{2019}ll" | "I\u{2019}d"
    )
}

fn is_mid_sentence(before: &str) -> bool {
    // Walk backward past spaces/tabs (not newlines) to find the last meaningful character.
    for ch in before.chars().rev() {
        if ch == '\n' || ch == '\r' {
            return false;
        }
        if ch.is_whitespace() {
            continue;
        }
        return !is_sentence_ender(ch);
    }
    // Empty or only spaces since start of field.
    false
}

fn lowercase_sentence_initial_word(text: &str) -> String {
    let Some(first) = text.chars().next() else {
        return String::new();
    };
    if !first.is_uppercase() {
        return text.to_string();
    }

    // Extract the leading word token (letters + apostrophes).
    let word_end = text
        .char_indices()
        .find(|&(_, c)| !(c.is_alphabetic() || c == '\'' || c == '\u{2019}'))
        .map(|(i, _)| i)
        .unwrap_or(text.len());
    let first_word = &text[..word_end];

    // Keep "I", "I'm", etc. capitalized.
    if is_preserved_first_word(first_word) {
        return text.to_string();
    }

    // Keep all-caps acronyms (API, URL, HTTP) and camelCase/PascalCase identifiers (MacOS, iPhone, GitHub).
    let mut letters = first_word.chars().filter(|c| c.is_alphabetic());
    if letters.next().is_some() && letters.any(|c| c.is_uppercase()) {
        return text.to_string();
    }

    // Lowercase only the first character.
    let rest = &text[first.len_utf8()..];
    format!("{}{}", first.to_lowercase(), rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_context_smart_spacing_and_capitalization() {
        assert_eq!(
            format("Hello world", None, None),
            "Hello world",
            "no context leaves text unchanged"
        );
        assert_eq!(
            format("Hello world", Some(""), Some("")),
            "Hello world",
            "empty field keeps capital"
        );
        assert_eq!(
            format("Hello world", Some("First sentence. "), Some("")),
            "Hello world",
            "after period keeps capital"
        );
        assert_eq!(
            format("Hello world", Some("First line.\n"), Some("")),
            "Hello world",
            "after newline keeps capital"
        );
        assert_eq!(
            format("World", Some("Hello"), Some("")),
            " world",
            "inserts leading space and lowercases mid-sentence"
        );
        assert_eq!(
            format("World", Some("Hello "), Some("today")),
            "world ",
            "inserts trailing space when followed by word"
        );
        assert_eq!(
            format("World", Some("Hello "), Some(".")),
            "world",
            "no trailing space before period"
        );
        assert_eq!(
            format("I'm here", Some("Hello, "), Some("")),
            "I'm here",
            "preserves pronoun I'm mid-sentence"
        );
        assert_eq!(
            format("API key", Some("the "), Some("")),
            "API key",
            "preserves acronym API mid-sentence"
        );
        assert_eq!(
            format("GitHub repo", Some("my "), Some("")),
            "GitHub repo",
            "preserves PascalCase mid-sentence"
        );
        assert_eq!(
            format("Test", Some("("), Some(")")),
            "test",
            "no space inside parens"
        );
    }
}
