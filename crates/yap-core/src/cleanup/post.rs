// Ported from anomalyco/hex (MIT License): https://github.com/anomalyco/hex
//! Post-tagger consistency passes for cleanup schema 3:
//! - normalize mixed-dot spoken emails ("Alex.smith at example.com" -> "alex.smith@example.com")
//! - align email handles to explicit spoken names
//! - normalize developer tokens (versions, extensions, CLI flags, env vars)

mod dev_itn;

use regex::Regex;
use std::sync::LazyLock;

pub(super) fn finish(text: &str) -> String {
    dev_itn::normalize_developer_tokens(&align_email_handles(&normalize_mixed_dot_emails(text)))
}

static EMAIL_HANDLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b([A-Za-z]+)\.([A-Za-z]{4,})@([A-Za-z0-9](?:[A-Za-z0-9.-]*[A-Za-z0-9])?)")
        .expect("a fixed pattern compiles")
});

static MIXED_DOT_EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"([A-Za-z][A-Za-z0-9_-]*(?:\.[A-Za-z][A-Za-z0-9_-]*)+)[ \t]+[Aa][Tt][ \t]+([A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?(?:(?:\.|[ \t]+[Dd][Oo][Tt][ \t]+)[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?)+)",
    )
    .expect("a fixed pattern compiles")
});

static SPOKEN_DOT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[ \t]+[Dd][Oo][Tt][ \t]+").expect("a fixed pattern compiles"));

const EMAIL_TLDS: &[&str] = &[
    "com", "org", "net", "io", "dev", "ai", "co", "app", "edu", "gov", "ly", "gg", "xyz", "me",
    "uk", "ca", "de", "fr", "jp", "us", "au", "eu", "nl", "ch", "se", "nz", "in", "br", "es", "it",
    "info", "biz",
];

const LOCAL_BLOCKED_SUFFIXES: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "py", "go", "sh", "zsh", "so", "md", "mdx", "json", "jsonl",
    "ndjson", "toml", "yaml", "yml", "txt", "html", "css", "scss", "sql", "swift", "kt", "java",
    "rb", "php", "cpp", "hpp", "c", "h", "wgsl", "onnx", "gguf", "plist", "xcprivacy", "proto",
    "graphql", "tf", "nix", "lua", "zig", "csv", "xml", "pdf", "png", "jpg", "jpeg", "svg", "gif",
    "mp3", "mp4", "wav", "zip", "tar", "gz", "dmg", "pkg", "app", "exe", "dll", "log", "env",
    "lock", "bak", "tmp", "cfg", "ini", "conf", "com", "org", "net", "io", "dev", "ai", "edu",
    "gov", "xyz", "gg",
];

const OPEN_QUOTES_BRACKETS: &[char] = &['(', '[', '{', '"', '\'', '\u{201c}', '\u{2018}'];
const CLOSE_PUNCT: &[char] = &[
    ',', '.', '?', '!', ';', ':', ')', ']', '}', '"', '\'', '\u{201d}', '\u{2019}',
];

fn is_title_name(word: &str, min_chars: usize) -> bool {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_alphabetic() || !first.is_uppercase() {
        return false;
    }
    let mut count = 1;
    for ch in chars {
        if !ch.is_alphabetic() || !ch.is_lowercase() {
            return false;
        }
        count += 1;
    }
    count >= min_chars
}

fn edit_distance(left: &str, right: &str) -> usize {
    let right_chars: Vec<char> = right.chars().collect();
    let mut prev: Vec<usize> = (0..=right_chars.len()).collect();
    let mut curr = vec![0; right_chars.len() + 1];
    for (i, lc) in left.chars().enumerate() {
        curr[0] = i + 1;
        for (j, &rc) in right_chars.iter().enumerate() {
            let cost = usize::from(lc != rc);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[right_chars.len()]
}

fn match_case(template: &str, lower_value: &str) -> String {
    if template.chars().all(char::is_uppercase) {
        return lower_value.to_uppercase();
    }
    let mut t_chars = template.chars();
    if t_chars.next().is_some_and(char::is_uppercase) && t_chars.all(char::is_lowercase) {
        let mut out_chars = lower_value.chars();
        if let Some(first) = out_chars.next() {
            return first.to_uppercase().chain(out_chars).collect();
        }
    }
    lower_value.to_owned()
}

pub(super) fn normalize_mixed_dot_emails(text: &str) -> String {
    if !text.contains('.') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for caps in MIXED_DOT_EMAIL.captures_iter(text) {
        let Some(full) = caps.get(0) else {
            continue;
        };
        let left_ok = text[..full.start()]
            .chars()
            .next_back()
            .is_none_or(|ch| ch.is_whitespace() || OPEN_QUOTES_BRACKETS.contains(&ch));
        let right_ok = text[full.end()..]
            .chars()
            .next()
            .is_none_or(|ch| ch.is_whitespace() || CLOSE_PUNCT.contains(&ch));
        if !left_ok || !right_ok {
            continue;
        }
        let local_lower = caps[1].to_lowercase();
        let segments: Vec<&str> = local_lower.split('.').collect();
        if !segments.iter().any(|seg| seg.len() >= 2) {
            continue;
        }
        if segments
            .last()
            .is_some_and(|suffix| LOCAL_BLOCKED_SUFFIXES.contains(suffix))
        {
            continue;
        }
        let domain_lower = SPOKEN_DOT.replace_all(&caps[2], ".").to_lowercase();
        let Some((_, tld)) = domain_lower.rsplit_once('.') else {
            continue;
        };
        if !EMAIL_TLDS.contains(&tld) {
            continue;
        }
        out.push_str(&text[last..full.start()]);
        out.push_str(&local_lower);
        out.push('@');
        out.push_str(&domain_lower);
        last = full.end();
    }
    if last == 0 {
        return text.to_owned();
    }
    out.push_str(&text[last..]);
    out
}

pub(super) fn align_email_handles(text: &str) -> String {
    if !text.contains('@') {
        return text.to_owned();
    }
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut spoken_names: Vec<(String, String)> = Vec::new();
    for pair in tokens.windows(2) {
        let first_raw = pair[0].trim_start_matches(OPEN_QUOTES_BRACKETS);
        if !is_title_name(first_raw, 3) {
            continue;
        }
        let second_trimmed = pair[1].trim_end_matches(CLOSE_PUNCT);
        let second_raw = second_trimmed
            .strip_suffix("'s")
            .or_else(|| second_trimmed.strip_suffix("\u{2019}s"))
            .unwrap_or(second_trimmed);
        if !is_title_name(second_raw, 4) {
            continue;
        }
        let entry = (first_raw.to_lowercase(), second_raw.to_lowercase());
        if !spoken_names.contains(&entry) {
            spoken_names.push(entry);
        }
    }
    if spoken_names.is_empty() {
        return text.to_owned();
    }
    EMAIL_HANDLE
        .replace_all(text, |caps: &regex::Captures<'_>| {
            let raw_first = &caps[1];
            let raw_last = &caps[2];
            let domain = &caps[3];
            let first_lower = raw_first.to_lowercase();
            let last_lower = raw_last.to_lowercase();
            if spoken_names
                .iter()
                .any(|(f, l)| f == &first_lower && l == &last_lower)
            {
                return caps[0].to_owned();
            }
            let mut candidate: Option<&str> = None;
            for (f, l) in &spoken_names {
                if f == &first_lower && edit_distance(&last_lower, l) == 1 {
                    if candidate.is_some_and(|prev| prev != l.as_str()) {
                        return caps[0].to_owned();
                    }
                    candidate = Some(l.as_str());
                }
            }
            match candidate {
                Some(target_last) => {
                    let aligned_last = match_case(raw_last, target_last);
                    format!("{raw_first}.{aligned_last}@{domain}")
                }
                None => caps[0].to_owned(),
            }
        })
        .into_owned()
}
