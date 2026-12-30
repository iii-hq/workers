/**
 * What a host does with the messages of the Chat (`message` in catalog.json, catalogue 10), in plain JS: which calls of
 * an answer are drawn as one message, and when a message may take another height. The iii apps have their own; this is
 * the reference their test vectors are worked out with (vectors/message.json).
 */

/**
 * `message.fold`: the messages of one answer, for the declarations of the workers on the engine and the answer's calls
 * in the order they were made (`{fn, state: 'started' | 'done' | 'failed'}`). Each is `{id, at, calls}`: `at` the
 * place of its first call, `calls` the places of all of them. The other calls are the rows they always were.
 */
export function foldMessages(declarations, calls, most = 200) {
  const of = new Map()
  for (const decl of declarations) for (const fn of decl.of) if (!of.has(fn)) of.set(fn, decl)
  const messages = []
  const open = new Map()
  calls.forEach(({ fn, state }, at) => {
    const decl = of.get(fn)
    if (!decl || state === 'failed' || (state === 'started' && decl.when !== 'started')) return
    let message = open.get(decl)
    if (!message || message.calls.length === most) {
      message = { id: decl.id, at, calls: [] }
      open.set(decl, message)
      messages.push(message)
    }
    message.calls.push(at)
  })
  return messages
}

/** `message.height`: ms between two heights of a message. */
export const HEIGHT_EVERY_MS = 1000

/**
 * `message.height`: how tall a message is at `now`, when its body wants `wants` (dp) and may have `most`. `height` is
 * what it has (null before the first), `since` when it took it, `held` whether a finger or a button of the mouse is
 * down on it. `again`: when to ask once more, null when it has what it wants, or waits to be let go.
 */
export function messageHeight({ height, since, wants, most, held, now }) {
  const next = Math.min(Math.max(0, wants), most)
  if (height === null) return { height: next, again: null }
  if (next === height || held) return { height, again: null }
  const due = since + HEIGHT_EVERY_MS
  return now >= due ? { height: next, again: null } : { height, again: due }
}

/**
 * `context.pip`: the squares of `{done, all}` in a conversation's header, `{squares, full}`; null for what is no
 * count of anything. Past `most` they are in proportion, and still say whether anything is done and whether all is.
 */
export function pipSquares(done, all, most) {
  if (!Number.isInteger(done) || !Number.isInteger(all) || all < 1 || done < 0 || done > all) return null
  if (all <= most) return { squares: all, full: done }
  const near = Math.round((done / all) * most)
  const full = done === all ? most : Math.min(Math.max(near, done > 0 ? 1 : 0), most - 1)
  return { squares: most, full }
}
