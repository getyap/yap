// Ported from anomalyco/hex (MIT License): https://github.com/anomalyco/hex
// Schema-3 delta renderer (5-head punct_pair 9x131, case_logits, span_logits
// closed-grammar ITN, and anchored clock formatting).
import Foundation

public enum CleanupITN {
    public enum Kind: Sendable {
        case number, email, url, code, unit
    }

    private static let unitsMap: [String: Int] = [
        "zero": 0, "oh": 0, "one": 1, "two": 2, "three": 3, "four": 4,
        "five": 5, "six": 6, "seven": 7, "eight": 8, "nine": 9,
        "ten": 10, "eleven": 11, "twelve": 12, "thirteen": 13, "fourteen": 14,
        "fifteen": 15, "sixteen": 16, "seventeen": 17, "eighteen": 18, "nineteen": 19,
    ]
    private static let tensMap: [String: Int] = [
        "twenty": 20, "thirty": 30, "forty": 40, "fifty": 50,
        "sixty": 60, "seventy": 70, "eighty": 80, "ninety": 90,
    ]
    private static let scalesMap: [String: Int] = [
        "thousand": 1_000, "million": 1_000_000, "billion": 1_000_000_000,
    ]
    private static let ordinals: [String: (Int, String)] = [
        "first": (1, "st"), "second": (2, "nd"), "third": (3, "rd"), "fourth": (4, "th"),
        "fifth": (5, "th"), "sixth": (6, "th"), "seventh": (7, "th"), "eighth": (8, "th"),
        "ninth": (9, "th"), "tenth": (10, "th"), "eleventh": (11, "th"), "twelfth": (12, "th"),
        "thirteenth": (13, "th"), "fourteenth": (14, "th"), "fifteenth": (15, "th"),
        "sixteenth": (16, "th"), "seventeenth": (17, "th"), "eighteenth": (18, "th"),
        "nineteenth": (19, "th"), "twentieth": (20, "th"), "thirtieth": (30, "th"),
    ]
    private static let currencies: [String: String] = [
        "dollar": "$", "dollars": "$", "buck": "$", "bucks": "$",
        "euro": "€", "euros": "€", "pound": "£", "pounds": "£",
    ]
    private static let timeLeads: Set<String> = [
        "at", "by", "around", "until", "till", "from", "to", "before", "after", "between", "about", "past",
    ]
    private static let timeFollowers: Set<String> = [
        "am", "pm", "a.m", "p.m", "oclock", "o'clock", "hours", "local", "utc", "gmt",
    ]

    private static func grouped(_ value: Int) -> String {
        let s = String(value)
        guard s.count > 3 else { return s }
        var out = ""
        for (idx, ch) in s.reversed().enumerated() {
            if idx > 0 && idx % 3 == 0 { out.append(",") }
            out.append(ch)
        }
        return String(out.reversed())
    }

    private static func intWords(_ words: [String]) -> Int? {
        guard !words.isEmpty else { return nil }
        if words.count == 1, let direct = Int(words[0]), words[0].allSatisfy(\.isNumber) {
            return direct
        }
        var total = 0
        var current = 0
        var seenAny = false
        for w in words {
            if w == "and" { continue }
            if let u = unitsMap[w] {
                if u == 0 && words.count > 1 && w == "oh" { return nil }
                current += u
                seenAny = true
            } else if let t = tensMap[w] {
                current += t
                seenAny = true
            } else if w == "hundred" {
                current = (current == 0 ? 1 : current) * 100
                seenAny = true
            } else if let scale = scalesMap[w] {
                total += (current == 0 ? 1 : current) * scale
                current = 0
                seenAny = true
            } else {
                return nil
            }
        }
        return seenAny ? total + current : nil
    }

    public static func number(_ tokens: [String]) -> String? {
        formatNumber(tokens, prev: nil, next: nil)
    }

    private static func formatTime(_ norms: [String], timeLead: Bool, timeFollower: Bool) -> String? {
        guard !norms.isEmpty else { return nil }
        var end = norms.count
        var meridiem: String?
        if let last = norms.last, ["am", "pm", "a.m", "p.m"].contains(last) {
            meridiem = last.hasPrefix("a") ? "am" : "pm"
            end -= 1
        }
        let body = Array(norms[0..<end])
        guard !body.isEmpty else { return nil }
        if let meridiem {
            if body.count == 1, let h = intWords(body), (1...12).contains(h) {
                return "\(h) \(meridiem)"
            }
            if body.count >= 2, let h = intWords([body[0]]), (1...12).contains(h) {
                let minPart = Array(body.dropFirst())
                if minPart.count == 2 && minPart[0] == "oh", let d = unitsMap[minPart[1]], d < 10 {
                    return String(format: "%d:0%d %@", h, d, meridiem)
                }
                if let m = intWords(minPart), (1...59).contains(m) {
                    return String(format: "%d:%02d %@", h, m, meridiem)
                }
            }
            return nil
        }
        guard timeLead || timeFollower else { return nil }
        if body.count >= 2, let h = intWords([body[0]]), (0...23).contains(h) {
            let minPart = Array(body.dropFirst())
            if minPart.count == 2 && minPart[0] == "oh", let d = unitsMap[minPart[1]], d < 10 {
                return String(format: "%d:0%d", h, d)
            }
            if let m = intWords(minPart), (10...59).contains(m) {
                return String(format: "%d:%02d", h, m)
            }
        }
        return nil
    }

    private static func formatNumber(_ tokens: [String], prev: String?, next: String?) -> String? {
        let norms = tokens.map(CleanupSafety.norm)
        guard !norms.isEmpty, norms.allSatisfy({ !$0.isEmpty }) else { return nil }
        let count = norms.count
        if let next, ["hundred", "thousand", "million", "billion"].contains(CleanupSafety.norm(next)) {
            return nil
        }
        // Currency
        if count >= 2, let sym = currencies[norms[count - 1]],
           let val = intWords(Array(norms[0..<(count - 1)])) {
            let text = val >= 1000 ? grouped(val) : String(val)
            return "\(sym)\(text)"
        }
        // Percent
        if count >= 2, (norms[count - 1] == "percent" || norms[count - 1] == "percentage"),
           let val = intWords(Array(norms[0..<(count - 1)])) {
            return "\(val)%"
        }
        // Time
        let timeLead = prev.map { timeLeads.contains(CleanupSafety.norm($0)) } ?? false
        let timeFollower = next.map { timeFollowers.contains(CleanupSafety.norm($0)) } ?? false
        if let t = formatTime(norms, timeLead: timeLead, timeFollower: timeFollower) {
            return t
        }
        // Ordinals
        if let (val, suffix) = ordinals[norms[count - 1]] {
            if count == 1 {
                if let next, ["one", "ones"].contains(CleanupSafety.norm(next)) { return nil }
                if norms[0] == "second", let prev,
                   ["a", "another", "each", "every", "one", "per", "split"].contains(CleanupSafety.norm(prev)) {
                    return nil
                }
                return "\(val)\(suffix)"
            }
            if let prefix = intWords(Array(norms[0..<(count - 1)])) {
                return "\(prefix + val)\(suffix)"
            }
        }
        // k / grand
        if count >= 2, (norms[count - 1] == "k" || norms[count - 1] == "grand"),
           let val = intWords(Array(norms[0..<(count - 1)])) {
            return "\(val)k"
        }
        // Decimal point
        if let pt = norms.firstIndex(of: "point"), pt > 0, pt + 1 < count,
           let whole = intWords(Array(norms[0..<pt])) {
            let frac = norms[(pt + 1)...].compactMap { unitsMap[$0] }
            if frac.count == count - pt - 1 {
                return "\(whole).\(frac.map(String.init).joined())"
            }
        }
        // Plain integer (only multi-word or >= 10 or explicit digits, matching Hex's prose guard for single small numbers)
        if let val = intWords(norms) {
            if count == 1 && val < 10 && !tokens[0].allSatisfy(\.isNumber) {
                // Keep standalone single-word small prose numbers ("five", "six") as prose unless
                // paired with a time/currency/unit context; model only tags B_NUMBER when it wants ITN.
                return String(val)
            }
            return val >= 1000 ? grouped(val) : String(val)
        }
        return nil
    }

    private static func formatUnit(_ tokens: [String]) -> String? {
        let norms = tokens.map(CleanupSafety.norm)
        let count = norms.count
        guard count >= 2 else { return nil }
        if count >= 3,
           (norms[count - 2] == "degree" || norms[count - 2] == "degrees"),
           (norms[count - 1] == "fahrenheit" || norms[count - 1] == "celsius"),
           let val = intWords(Array(norms[0..<(count - 2)])) {
            let scale = norms[count - 1] == "fahrenheit" ? "°F" : "°C"
            return "\(val) \(scale)"
        }
        let unitWords: Set<String> = [
            "ms", "millisecond", "milliseconds", "second", "seconds", "minute", "minutes",
            "hour", "hours", "kb", "mb", "gb", "tb", "px", "em", "rem", "kg", "g", "mg",
            "km", "m", "cm", "mm", "lb", "lbs", "oz", "ft", "in", "mph", "hz", "khz", "mhz", "ghz",
        ]
        guard unitWords.contains(norms[count - 1]),
              let val = intWords(Array(norms[0..<(count - 1)])) else { return nil }
        let formatted = val >= 1000 ? grouped(val) : String(val)
        return "\(formatted) \(tokens[count - 1])"
    }

    private static func formatEmail(_ tokens: [String]) -> String? {
        let norms = tokens.map(CleanupSafety.norm)
        guard let atIdx = norms.firstIndex(of: "at"), atIdx > 0, atIdx + 1 < norms.count else { return nil }
        let local = norms[0..<atIdx].map { $0 == "dot" ? "." : ($0 == "dash" ? "-" : ($0 == "underscore" ? "_" : $0)) }.joined()
        let domain = norms[(atIdx + 1)...].map { $0 == "dot" ? "." : ($0 == "dash" ? "-" : $0) }.joined()
        guard !local.isEmpty, domain.contains("."), !domain.hasPrefix("."), !domain.hasSuffix(".") else { return nil }
        return "\(local)@\(domain)"
    }

    private static func formatUrl(_ tokens: [String]) -> String? {
        let norms = tokens.map(CleanupSafety.norm)
        guard norms.contains("dot") else { return nil }
        let joined = norms.map { $0 == "dot" ? "." : ($0 == "slash" ? "/" : ($0 == "dash" ? "-" : $0)) }.joined()
        guard joined.contains("."), !joined.hasPrefix("."), !joined.hasSuffix(".") else { return nil }
        return joined
    }

    public static func formatWithContext(
        kind: Kind,
        tokens: [String],
        prev: String?,
        next: String?
    ) -> String? {
        guard !tokens.isEmpty else { return nil }
        var cores = tokens
        let leadPunct: Set<Character> = ["(", "[", "{", "\"", "'", "“", "‘"]
        let trailPunct: Set<Character> = [",", ".", "?", "!", ";", ":", ")", "]", "}", "\"", "'", "”", "’"]

        var lead = ""
        while let first = cores[0].first, leadPunct.contains(first), cores[0].count > 1 {
            lead.append(cores[0].removeFirst())
        }
        let lastIdx = cores.count - 1
        var trail = ""
        while let last = cores[lastIdx].last, trailPunct.contains(last), cores[lastIdx].count > 1 {
            trail.insert(cores[lastIdx].removeLast(), at: trail.startIndex)
        }
        let clauseMarks: Set<Character> = [",", ".", "?", "!", ";", ":"]
        let prevInClause: String? = prev.flatMap { p in
            var s = p
            while let last = s.last, ["\"", "'", "”", "’", ")", "]", "}"].contains(last) { s.removeLast() }
            return s.last.map { clauseMarks.contains($0) } == true ? nil : p
        }
        let nextInClause: String? = trail.contains(where: { clauseMarks.contains($0) }) ? nil : next

        let formatted: String?
        switch kind {
        case .number:
            // Preserve single-word spelled numbers ("five", "six") in plain prose unless
            // part of a time/currency/ordinal/multi-word span, matching Hex's ITN guard.
            let isSinglePlainWord = cores.count == 1
                && !cores[0].allSatisfy(\.isNumber)
                && ordinals[CleanupSafety.norm(cores[0])] == nil
                && !(nextInClause.map { ["am", "pm", "a.m", "p.m"].contains(CleanupSafety.norm($0)) } ?? false)
            formatted = isSinglePlainWord ? nil : formatNumber(cores, prev: prevInClause, next: nextInClause)
        case .unit:
            formatted = formatUnit(cores)
        case .email:
            formatted = formatEmail(cores)
        case .url:
            formatted = formatUrl(cores)
        case .code:
            formatted = nil
        }
        return formatted.map { "\(lead)\($0)\(trail)" }
    }
}

enum CleanupClock {
    private static let timeLeads: Set<String> = [
        "at", "by", "around", "until", "till", "til", "from", "to", "before", "after", "between", "about", "past",
    ]
    private static let timeFollowers: Set<String> = [
        "am", "pm", "a.m", "p.m", "a.m.", "p.m.", "o'clock", "hours", "local", "utc", "gmt", "est", "pst", "cet",
    ]
    private static let meridiems: Set<String> = ["am", "pm", "a.m", "p.m", "a.m.", "p.m."]
    private static let amountLeads: Set<String> = [
        "priced", "trading", "trades", "traded", "valued", "sold", "selling", "costs", "cost",
        "rated", "capped", "pegged", "peaked", "pinned", "locked", "measured", "clocked",
        "benchmarked", "stayed",
    ]
    private static let amountFollowers: Set<String> = [
        "percent", "percentage", "per", "times", "x", "a", "an", "each", "apiece", "points", "point",
        "gb", "mb", "kb", "tb", "ms", "ns", "us", "ghz", "mhz", "khz", "hz", "fps", "db", "px", "rem", "em",
        "people", "words", "lines", "items", "requests", "records", "users", "files", "rows", "columns",
        "ports", "years", "dollars", "meters", "metres", "feet", "inches", "cm", "mm", "km", "miles",
        "kg", "grams", "lbs", "pounds", "liters", "litres", "seconds", "minutes", "days", "weeks", "months",
    ]
    private static let leadOpeners: Set<Character> = ["(", "\"", "'", "["]
    private static let trailPunct: Set<Character> = [",", ".", "?", "!", ";", ":", ")", "\"", "'", "]"]

    private static func endsSentence(_ word: String) -> Bool {
        var s = word
        while let last = s.last, ["\"", "'", ")", "]", "}", "\u{201D}", "\u{2019}"].contains(last) {
            s.removeLast()
        }
        return s.last.map { $0 == "." || $0 == "?" || $0 == "!" } ?? false
    }

    private static func dottedClockTime(beforeLead: String, lead: String, word: String, next: String) -> String? {
        var s = word
        var leadP = ""
        while let first = s.first, leadOpeners.contains(first) {
            leadP.append(s.removeFirst())
        }
        var trailP = ""
        while let last = s.last, trailPunct.contains(last) {
            trailP.insert(s.removeLast(), at: trailP.startIndex)
        }
        var meridiem = ""
        let lower = s.lowercased()
        if lower.hasSuffix("am") || lower.hasSuffix("pm") {
            meridiem = String(s.suffix(2))
            s = String(s.dropLast(2))
        }
        let parts = s.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 2,
              (1...2).contains(parts[0].count), parts[0].allSatisfy({ $0.isASCII && $0.isNumber }),
              parts[1].count == 2, parts[1].allSatisfy({ $0.isASCII && $0.isNumber }),
              let hour = Int(parts[0]), (1...23).contains(hour),
              let minute = Int(parts[1]), (0...59).contains(minute)
        else { return nil }

        let follows = trailP.isEmpty ? CleanupSafety.norm(next) : ""
        if amountFollowers.contains(follows) { return nil }
        let timed = !meridiem.isEmpty || meridiems.contains(follows) || follows == "o'clock"
        if !timed {
            let leadNorm = CleanupSafety.norm(lead)
            let beforeNorm = CleanupSafety.norm(beforeLead)
            if !timeLeads.contains(leadNorm) || amountLeads.contains(beforeNorm) {
                return nil
            }
        }
        return "\(leadP)\(parts[0]):\(parts[1])\(meridiem)\(trailP)"
    }

    static func formatText(_ text: String) -> String {
        // Context-anchored 4-digit 24-hour times ("at 1830." -> "at 18:30.")
        // and dotted clock times ("at 10.30." -> "at 10:30.").
        let atoms = CleanupAtoms(text)
        guard !atoms.items.isEmpty else { return text }
        var out = atoms.leading
        let items = atoms.items
        for i in items.indices {
            var core = items[i].core
            let norm = CleanupSafety.norm(core)
            var lead = i > 0 ? items[i - 1].core : ""
            var beforeLead = i > 1 ? items[i - 2].core : ""
            if !lead.isEmpty && endsSentence(lead) {
                lead = ""
                beforeLead = ""
            }
            let next = i + 1 < items.count ? items[i + 1].core : ""

            if norm.count == 4, norm.allSatisfy({ $0.isASCII && $0.isNumber }),
               let hh = Int(norm.prefix(2)), let mm = Int(norm.suffix(2)),
               (0...23).contains(hh), (0...59).contains(mm),
               !(hh == 19 || hh == 20 && mm <= 30 && i > 0 && ["in", "since", "year", "born"].contains(CleanupSafety.norm(items[i - 1].core))) {
                let prevOk = !lead.isEmpty && timeLeads.contains(CleanupSafety.norm(lead))
                    && !lead.hasSuffix(",") && !lead.hasSuffix(".")
                let nextOk = !next.isEmpty && timeFollowers.contains(CleanupSafety.norm(next))
                if prevOk || nextOk {
                    if let range = core.range(of: norm) {
                        core.replaceSubrange(range, with: "\(norm.prefix(2)):\(norm.suffix(2))")
                    }
                }
            } else if let dotted = dottedClockTime(beforeLead: beforeLead, lead: lead, word: core, next: next) {
                core = dotted
            }
            out += core + items[i].trailingSep
        }
        return out
    }
}

enum CleanupRender {
    private static let leadOpeners: Set<Character> = ["(", "[", "{", "\"", "'", "\u{201C}", "\u{2018}", "\u{00AB}"]
    private static let proseClosers: Set<Character> = [",", "?", "!", ";", ":", "\"", "\u{201D}", ")", "]"]
    private static let cliOnlyCommands: Set<String> = [
        "bunx", "chmod", "chown", "journalctl", "kubectl", "mkdir", "npm", "npx",
        "pnpm", "podman", "pytest", "rustc", "rustup", "sudo", "systemctl",
    ]
    private static let cliSubcommands: Set<String> = [
        "branch", "build", "check", "checkout", "clippy", "clone", "commit", "diff",
        "fetch", "fmt", "install", "log", "merge", "nextest", "pull", "push",
        "rebase", "run", "stash", "status", "test",
    ]

    private static func preservesLowercaseSentenceStart(_ word: String, next: String?) -> Bool {
        var rest = word
        while let first = rest.first, leadOpeners.contains(first) { rest.removeFirst() }
        while let last = rest.last, proseClosers.contains(last) { rest.removeLast() }
        let core: String
        if rest.hasSuffix(".") && !rest.dropLast().contains(".") {
            core = String(rest.dropLast())
        } else {
            core = rest
        }
        if core == "etc" || core == "vs" || cliOnlyCommands.contains(core) { return true }
        if (core == "git" || core == "cargo"), let arg = next {
            var argCore = arg
            while let last = argCore.last, proseClosers.contains(last) { argCore.removeLast() }
            while argCore.last == "." { argCore.removeLast() }
            if argCore.hasPrefix("-") || cliSubcommands.contains(argCore) { return true }
        }
        return false
    }

    private static func winner(_ logits: [Float], floor: Double) -> Int {
        var peak: Float = -.infinity
        var best = 0
        for (i, v) in logits.enumerated() where v > peak {
            peak = v
            best = i
        }
        var total = 0.0
        for v in logits { total += exp(Double(v - peak)) }
        return (1.0 / total) >= floor ? best : 0
    }

    private static func casing(_ raw: String, edit: Int) -> String {
        guard let first = raw.unicodeScalars.first else { return "" }
        let tail = String(raw.unicodeScalars.dropFirst())
        switch edit {
        case 1: return String(first).uppercased() + tail
        case 2: return String(first).lowercased() + tail
        case 3: return raw.uppercased()
        default: return raw
        }
    }

    private static func punctuation(_ core: String, sep: String, edit: Int, next: String?) -> (String, String) {
        if edit == 0 || (next == nil && (edit == 7 || edit == 8)) {
            return (core, sep)
        }
        let quoteClosers: Set<Character> = ["\"", "'", "”", "’", ")", "]", "}"]
        let punctChars: Set<Character> = [",", ".", "?", "!", ";", ":", "—", "–"]
        var end = core.endIndex
        while end > core.startIndex {
            let prev = core.index(before: end)
            if quoteClosers.contains(core[prev]) { end = prev } else { break }
        }
        var bareEnd = end
        while bareEnd > core.startIndex {
            let prev = core.index(before: bareEnd)
            if punctChars.contains(core[prev]) { bareEnd = prev } else { break }
        }
        let bare = String(core[..<bareEnd])
        let suffix = String(core[end...])
        let mark: String
        switch edit {
        case 2: mark = ","
        case 3: mark = "."
        case 4: mark = "?"
        case 5: mark = "!"
        case 6: mark = ":"
        default: mark = ""
        }
        let outCore = bare + mark + suffix
        var gap = String(sep.filter { !["—", "–", "-"].contains($0) })
        if edit == 7 {
            gap = "\n"
        } else if edit == 8 {
            gap = "\n- "
        } else if gap.isEmpty && !sep.isEmpty {
            if let right = next,
               right.unicodeScalars.first.map({ !CleanupAtoms.isCJK($0) }) == true,
               bare.unicodeScalars.last.map({ !CleanupAtoms.isCJK($0) }) ?? true {
                gap.append(" ")
            }
        }
        return (outCore, gap)
    }

    private static func danglingNonseamTerminal(
        leftRaw: String, atSentenceStart: Bool, rightRaw: String, clauseHasWh: Bool
    ) -> Bool {
        let left = CleanupSafety.norm(leftRaw)
        if left == "the" || left == "an" || leftRaw == "a" || (atSentenceStart && leftRaw == "A") {
            return true
        }
        if clauseHasWh { return false }
        let preps: Set<String> = [
            "about", "against", "among", "at", "between", "by", "despite", "during",
            "for", "from", "in", "into", "of", "on", "onto", "through", "to",
            "toward", "towards", "under", "upon", "via", "with", "within", "without",
        ]
        let auxs: Set<String> = [
            "am", "is", "are", "was", "were", "be", "isn't", "aren't", "wasn't", "weren't",
            "do", "does", "did", "don't", "doesn't", "didn't",
            "have", "has", "had", "haven't", "hasn't", "hadn't",
            "can", "can't", "cannot", "could", "couldn't", "should", "shouldn't",
            "would", "wouldn't", "will", "won't", "shall", "may", "might", "must",
        ]
        let right = CleanupSafety.norm(rightRaw).replacingOccurrences(of: "’", with: "'")
        return preps.contains(left) && auxs.contains(right)
    }

    static func render(
        atoms: CleanupAtoms,
        logits: [CleanupLogits],
        actions: [CleanupAction],
        spans: [Int],
        pair: CleanupConfig.PairReadout,
        decode: CleanupConfig.Decode
    ) -> String {
        let kept = actions.indices.filter { !actions[$0].isDelete }
        var out = atoms.leading
        var prevEndedSentence = true
        var prevEndedProseSentence = true
        var clauseHasWh = false
        var prevSurvivorEnd: Int?
        var m = 0

        let quoteClosers: Set<Character> = ["\"", "'", "”", "’", ")", "]", "}"]
        let stemClosers: Set<Character> = ["\"", "'", "”", "’", ")", "]", "}", "\u{00BB}"]
        let clauseMarks: Set<Character> = [",", ".", "?", "!", ";", ":"]
        let termMarks: Set<Character> = [".", "?", "!", "。", "？", "！"]
        let whWords: Set<String> = ["what", "which", "who", "whom", "where", "whatever", "whichever"]

        while m < kept.count {
            let start = kept[m]
            var i = start
            var core = atoms.items[i].core
            var consumed = 1

            if decode.use_itn && spans[i] % 2 == 1 {
                var end = i + 1
                while end < actions.count && spans[end] == spans[i] + 1 { end += 1 }
                let kinds: [CleanupITN.Kind] = [.number, .email, .url, .code, .unit]
                let kind = kinds[(spans[i] - 1) / 2]
                let words = atoms.items[i..<end].map(\.core)
                let prevWord = prevSurvivorEnd.map { atoms.items[$0].core }
                let nextAfter = (m + (end - i) < kept.count) ? atoms.items[kept[m + (end - i)]].core : nil
                if actions[i..<end].allSatisfy({ !$0.isDelete }),
                   let formatted = CleanupITN.formatWithContext(kind: kind, tokens: words, prev: prevWord, next: nextAfter) {
                    core = formatted
                    consumed = end - i
                    i = end - 1
                }
            }

            if atoms.items[start...i].contains(where: { whWords.contains(CleanupSafety.norm($0.core)) }) {
                clauseHasWh = true
            }

            let atom = atoms.items[i]
            let next = (m + consumed < kept.count) ? kept[m + consumed] : nil
            let nextCore = next.map { atoms.items[$0].core }
            let right = next ?? actions.count
            let seam = right > i + 1

            var features = Array(repeating: Float(0), count: 131)
            for k in 0..<64 { features[k] = logits[i].left[k] }
            if let j = next {
                for k in 0..<64 { features[64 + k] = logits[j].right[k] }
            }
            features[128] = seam ? 1.0 : 0.0
            features[129] = (atom.core.hasSuffix(",") || atom.trailingSep.contains("—")
                || atom.trailingSep.contains("–") || atom.trailingSep.contains("--")) ? 1.0 : 0.0
            let deletedHadTerminal = (i + 1 < right) && atoms.items[(i + 1)..<right].contains { a in
                var s = a.core
                while let last = s.last, quoteClosers.contains(last) { s.removeLast() }
                return s.last.map { $0 == "." || $0 == "?" || $0 == "!" } ?? false
            }
            features[130] = deletedHadTerminal ? 1.0 : 0.0

            var scores = Array(repeating: Float(0), count: 9)
            for row in 0..<9 {
                var sum = pair.bias[row]
                let w = pair.weight[row]
                for k in 0..<131 { sum += w[k] * features[k] }
                scores[row] = sum
            }

            var trimmedCore = atom.core
            while let last = trimmedCore.last, quoteClosers.contains(last) { trimmedCore.removeLast() }
            let rawPunct = (trimmedCore.last.map { clauseMarks.contains($0) } ?? false)
                || atom.trailingSep.contains("—") || atom.trailingSep.contains("–") || atom.trailingSep.contains("--")

            // Yap's recognizers all emit punctuated prose; restrict punctuation edits to
            // deletion seams and existing clause marks.
            for edit in 1..<9 {
                let allowed = (seam || rawPunct) && (1...4).contains(edit)
                if !allowed || (next == nil && (edit == 7 || edit == 8)) {
                    scores[edit] = -.infinity
                }
            }

            let locked = CleanupSafety.surfaceLocked(core)
                || atoms.items[start...i].contains(where: { CleanupSafety.surfaceLocked($0.core) })
            var punct = locked ? 0 : winner(scores, floor: !seam ? decode.min_nonseam_punct_edit_prob : decode.min_punct_edit_prob)
            if !seam && !rawPunct && (punct == 3 || punct == 4), let rightCore = nextCore,
               danglingNonseamTerminal(leftRaw: atom.core, atSentenceStart: prevEndedSentence, rightRaw: rightCore, clauseHasWh: clauseHasWh) {
                punct = 0
            }

            let caseEdit: Int
            if CleanupSafety.caseLocked(core) || atoms.items[start...i].contains(where: { CleanupSafety.caseLocked($0.core) }) {
                caseEdit = 0
            } else {
                var edit = winner(logits[start].caseLogits, floor: decode.min_case_edit_prob)
                let preservesLower = preservesLowercaseSentenceStart(core, next: nextCore)
                if (!prevEndedSentence || preservesLower) && edit == 1 { edit = 0 }
                let deletedFrom = prevSurvivorEnd.map { $0 + 1 } ?? 0
                if prevEndedProseSentence && deletedFrom < start && edit != 3 && !preservesLower
                    && atoms.items[deletedFrom..<start].contains(where: { CleanupSafety.startsUppercaseLetter($0.core) }) {
                    edit = 1
                }
                caseEdit = edit
            }

            let casedCore = casing(core, edit: caseEdit)
            let trailing = (next == nil && seam) ? (atoms.items.last?.trailingSep ?? atom.trailingSep) : atom.trailingSep
            let (finalCore, sep) = punctuation(casedCore, sep: trailing, edit: punct, next: nextCore)

            let endedNewline = sep.contains("\n")
            var stem = finalCore
            while let last = stem.last, stemClosers.contains(last) { stem.removeLast() }
            prevEndedProseSentence = endedNewline || (stem.last.map { termMarks.contains($0) } ?? false)
            prevEndedSentence = prevEndedProseSentence || stem.last == ":" || stem.last == "："
            if prevEndedSentence { clauseHasWh = false }
            prevSurvivorEnd = i
            out += finalCore + sep
            m += consumed
        }

        return decode.use_itn ? CleanupClock.formatText(out) : out
    }
}
