/* How Yap fits a dictation into the text around the cursor, ported from
   Sources/YapCore/TextContextFormatter.swift so the demo behaves like the app. */

const OPENING = new Set("([{\"'“‘`/-–—")
const CLOSING = new Set(".,;:!?)]}\"'”’%")
const SENTENCE_END = new Set(".!?\n\r")
const ALWAYS_CAPITAL = /^I(?:['’](?:m|ve|ll|d))?$/

const isSpace = (char: string) => /\s/.test(char)

function isMidSentence(before: string) {
  for (const char of [...before].reverse()) {
    if (char === "\n" || char === "\r") return false
    if (isSpace(char)) continue
    return !SENTENCE_END.has(char)
  }
  return false
}

function lowercaseFirst(text: string) {
  if (!/^\p{Lu}/u.test(text)) return text
  const word = text.match(/^[\p{L}'’]+/u)![0]
  if (ALWAYS_CAPITAL.test(word)) return text
  // API, GitHub and macOS keep the capitals they came with.
  if (/\p{Lu}/u.test(word.slice(1))) return text
  return text[0].toLowerCase() + text.slice(1)
}

export function fitToContext(said: string, before: string, after: string) {
  let out = isMidSentence(before) ? lowercaseFirst(said) : said
  const last = before.at(-1)
  if (
    last &&
    !isSpace(last) &&
    !OPENING.has(last) &&
    !CLOSING.has(out[0]) &&
    !isSpace(out[0])
  ) {
    out = ` ${out}`
  }
  const next = after[0]
  if (next && !isSpace(next) && !CLOSING.has(next) && !isSpace(out.at(-1)!)) {
    out = `${out} `
  }
  return out
}
