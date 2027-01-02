/**
 * Whether an iii app opens a bundle (catalogue 14, `protocol.opens` in catalog.json), in plain JS: the test host asks it,
 * and the iii apps have their own, with the cases of vectors/opens.json.
 */

/** The catalogues a bundle may use and the app doesn't draw. None: it opens. */
export function missing({ catalog, draws = [] }, { catalog: needs = 1, without = [] }) {
  const out = []
  for (let n = catalog + 1; n <= needs; n++) if (!draws.includes(n) && !without.includes(n)) out.push(n)
  return out
}
