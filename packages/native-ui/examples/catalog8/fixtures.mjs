/**
 * What the functions of the example answer, and the moment its pages are about.
 *
 *   createTestHost({ bundle, ns: 'catalog8', calls, now: NOW })
 *
 * A host whose tests are not JavaScript reads the same from
 * dist/fixtures.json, which build.mjs writes (README.md).
 */

/** Tuesday 15 December 2026, 14:26 UTC: today, on every page mounted with `{ now: NOW }`. */
export const NOW = Date.UTC(2026, 11, 15, 14, 26)

/** The functions of the example, all of `catalog8::`. */
export const FN = {
  /** `{}` → what Webhooks v2 comes to with 1 agent, with 2, … (the first is with 1). */
  paces: 'catalog8::paces',
  /** `{ticket, answer}`: the person answered a question. Answers null. */
  answer: 'catalog8::answer',
}

/** Tickets still to do before each day from today on, every 4 days, when `week` are done in one. */
const ahead = (week) => Array.from({ length: 9 }, (_, i) => Math.min(44, Math.round(24 + (week / 7) * 4 * (i + 1))))

/** `lands`: in days from today; it is due in 21. `low` and `high`: a slower week and a faster one. */
const PACES = [
  [1, 1.4],
  [2, 2.6],
  [3, 3.9],
  [4, 5.6],
  [5, 6.7],
  [6, 7.4],
].map(([agents, week]) => ({
  agents,
  lands: Math.round((20 / week) * 7),
  ahead: ahead(week),
  low: ahead(week * 0.82),
  high: ahead(week * 1.22),
}))

/** What the functions answer. */
export const answers = { [FN.paces]: PACES, [FN.answer]: null }

/** For `createTestHost`. */
export const calls = Object.fromEntries(Object.entries(answers).map(([fn, answer]) => [fn, () => answer]))
