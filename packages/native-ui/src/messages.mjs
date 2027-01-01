/**
 * What a host does with the messages of the Chat (`message` in catalog.json, catalogue 10), in plain JS: which calls of
 * an answer are drawn as one message, when a message may take another height, and what may be called by itself. The iii
 * apps have their own; this is the reference their test vectors are worked out with (vectors/message.json), and what the
 * test host goes by.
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

/**
 * `message.descriptor`: what a host has of a worker's `native_ui`: `'all'` of it, its `'messages'` alone, or `'nothing'`.
 * `builtIn`: the keys of what the host has built in. `draws`: the newest catalogue its pages are drawn by.
 */
export function descriptorHas({ v = 1, replaces, catalog = 1, app = true, messages = 0 }, { builtIn, draws }) {
  const known = v === 1 || (v === 2 && (replaces === undefined || (typeof replaces === 'string' && replaces !== '')))
  if (!known) return 'nothing'
  const stays = v === 2 && catalog > draws && builtIn.includes(replaces)
  if (app && !stays) return 'all'
  return messages ? 'messages' : 'nothing'
}

/** How tall the body of each i of a Crew is, in widths of it, over and over. */
const CREW_TALL = [1.1, 1.65, 2.1, 1.35, 1.8]
const CREW_MAX = 48

/**
 * Crew: where each i of `count` stands in `width` dp, `size` wide at the most. `words`: its items have labels, so each
 * begins where its share does. `u`: how wide an i is; `x`: its start; `h`: how tall its body is, on which there are half
 * a `u` of nothing and a head of one. `height`: from their feet to the top of the tallest there may be.
 */
export function crewOf({ count, width, size = 28, words = false }) {
  const n = Math.min(Math.max(0, count), CREW_MAX)
  const share = n ? width / n : 0
  const u = Math.max(4, Math.min(size, 40, share * 0.8))
  const all = Array.from({ length: n }, (_, i) => ({
    x: i * share + (words ? 0 : (share - u) / 2),
    h: CREW_TALL[i % CREW_TALL.length] * u,
  }))
  return { u, all, height: (Math.max(...CREW_TALL) + 1.5) * u }
}

/** `message.height`: ms between two heights of a message. */
export const HEIGHT_EVERY_MS = 1000

/**
 * `message.height`: how tall a message is at `now`, when its body wants `wants` (dp) and may have `most`. `height` is
 * what it has (null before the first), `since` when it took it, `held` whether a finger or a button of the mouse is
 * down on it, `told` whether it was given other calls since. `again`: when to ask once more, null when it has what it
 * wants, or waits to be let go.
 */
export function messageHeight({ height, since, wants, most, held, told, now }) {
  const next = Math.min(Math.max(0, wants), most)
  if (height === null) return { height: next, again: null }
  if (next === height || held) return { height, again: null }
  const due = told ? now : since + HEIGHT_EVERY_MS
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

/** `message.itself`: ms that a press counts for. */
export const PRESS_MS = 5000

/** Where a press is that is on no message: on a page or a widget of the worker's. */
const ELSEWHERE = 0

/**
 * `message.itself`: what a worker may have called while messages of it are drawn, by what is on screen and what the person
 * did. A host keeps one for each script that runs. A message is told by its instance id, from 1. `now`: ms of one clock.
 * A widget of the Context is one more message here, told by its place: the two may have the same id.
 *
 * The file of a piece is judged by the message the piece is in: a host knows which. A request of the script (`iii.call`,
 * words for the clipboard, a file of the person's that begins to go) doesn't say what asked, so it is judged by all there is of the worker.
 */
export class MessageRule {
  /** `messages`: the worker's messages, `{id, reads?}`; `widgets`: its widgets of the Context, the same. */
  constructor(messages = [], widgets = []) {
    const of = (place, list) => list.map((d) => [`${place} ${d.id}`, d.reads ?? []])
    this.reads = new Map([...of('message', messages), ...of('context', widgets)])
    this.messages = new Map()
    this.there = new Set()
    this.others = 0
    /** When what there is was last pressed, by its instance. */
    this.pressed = new Map()
    this.last = null
    this.closed = null
    this.drew = false
  }

  /** Message `id` is there, as instance `inst`; or widget `id`, where `place` is `context`. */
  mount(inst, id, place = 'message') {
    this.messages.set(inst, this.reads.get(`${place} ${id}`) ?? [])
    this.there.add(inst)
    this.drew = true
  }

  /** It isn't any more: its last picture still has its files, and a press on that is none. What one on it began goes on. */
  unmount(inst) {
    this.there.delete(inst)
    this.pressed.delete(inst)
  }

  /** So many pages and widgets of the worker's are there. */
  beside(count, now) {
    // What one says as it closes is still the person's, when they have just pressed it.
    if (this.others && !count && lately(this.pressed.get(ELSEWHERE), now)) this.closed = now
    this.others = count
  }

  /** The person pressed the message `inst`; with none, a page or a widget, where words they write count as well. */
  press(inst, now) {
    if (inst && !this.there.has(inst)) return
    this.pressed.set(inst || ELSEWHERE, now)
    this.last = { on: inst || ELSEWHERE, at: now }
  }

  /** The hold that was the last press there was taken back: it asked for nothing. */
  takeBack(inst) {
    this.pressed.delete(inst || ELSEWHERE)
    if (this.last?.on === (inst || ELSEWHERE)) this.last = null
  }

  /** Whether the file that a piece of the message `inst` shows may be asked of `fn`; with no `inst`, it is in no message. */
  mayRead(inst, fn, now) {
    if (!inst) return true
    return !!this.messages.get(inst)?.includes(fn) || lately(this.pressed.get(inst), now)
  }

  /** Whether a RemoteScreen there connects: in a message never. It asks for a page of its own as it is drawn. */
  mayStream(inst) {
    return !inst
  }

  /** Whether the script may copy words, and what else changes something without a function's name. */
  mayAct(now) {
    return !this.drew || this.others > 0 || lately(this.last?.at, now) || lately(this.closed, now)
  }

  /** Whether an `iii.call` of `fn` goes out. */
  mayCall(fn, now) {
    return this.mayAct(now) || [...this.reads.values()].some((reads) => reads.includes(fn))
  }
}

const lately = (at, now) => at !== null && at !== undefined && now - at <= PRESS_MS
