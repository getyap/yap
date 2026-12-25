/* History search, ported from Sources/YapCore/FuzzySearch.swift with the same scores,
   so whatever you type into the demo finds what the app would find. */

const MATCH = 16
const GAP_START = -3
const GAP_EXTENSION = -1
const CONSECUTIVE = 4
const MIN_SCORE_RATIO = 0.6

function boundaryBonus(chars: string[], i: number) {
  if (i === 0) return 10
  const [previous, current] = [chars[i - 1], chars[i]]
  if (/\s/.test(previous)) return 10
  if ("/,:;|-_.\\".includes(previous)) return 9
  const wordy = /[\p{L}\p{N}]/u
  if (!wordy.test(previous) && wordy.test(current)) return 8
  if (/\p{Ll}/u.test(previous) && /\p{Lu}/u.test(current)) return 7
  if (!/\p{N}/u.test(previous) && /\p{N}/u.test(current)) return 7
  return 0
}

type Cell = { at: number; score: number; run: number; from?: Cell }

/** Matched [start, end) ranges in `text`, or null when the query isn't in there. */
export function fuzzyMatch(
  query: string,
  text: string
): [number, number][] | null {
  const wanted = [...query.toLowerCase()].filter((char) => !/\s/.test(char))
  const chars = [...text]
  const m = wanted.length
  if (m === 0 || chars.length < m) return null

  let row: Cell[] = []
  wanted.forEach((char, i) => {
    const next: Cell[] = []
    chars.forEach((candidate, at) => {
      if (candidate.toLowerCase() !== char) return
      const bonus = boundaryBonus(chars, at)
      if (i === 0) {
        next.push({ at, score: MATCH + bonus * 2, run: bonus })
        return
      }
      let best: Cell | undefined
      for (const from of row) {
        const gap = at - from.at - 1
        if (gap < 0) break
        // Letters in a row keep the bonus of the word they started on.
        const run = gap === 0 ? Math.max(bonus, from.run) : bonus
        const score =
          from.score +
          MATCH +
          (gap === 0
            ? Math.max(run, CONSECUTIVE)
            : GAP_START + GAP_EXTENSION * (gap - 1) + bonus)
        if (!best || score > best.score) best = { at, score, run, from }
      }
      if (best) next.push(best)
    })
    row = next
  })

  const end = row.reduce<Cell | undefined>(
    (best, cell) => (!best || cell.score > best.score ? cell : best),
    undefined
  )
  const ideal = MATCH * m + 20 + 10 * (m - 1)
  if (!end || end.score < Math.ceil(ideal * MIN_SCORE_RATIO)) return null

  const ranges: [number, number][] = []
  let start = end.at
  for (let cell: Cell | undefined = end; cell; cell = cell.from) {
    start = cell.at
    if (ranges[0]?.[0] === start + 1) ranges[0][0] = start
    else ranges.unshift([start, start + 1])
  }
  // Letters scattered across a whole paragraph don't count as a find.
  return end.at - start + 1 <= m * 3 + 3 ? ranges : null
}
