// A terminal answers some control sequences by writing a reply back on its
// input channel: cursor-position and device-status reports (DSR), device
// attributes (DA), the mode and setting requests (DECRQM, DECRQSS), the version
// and terminfo requests (XTVERSION, XTGETTCAP) and the OSC colour queries. That
// is correct while the output is live — the program asked and is waiting.
//
// The IDE replays a pane's saved output into a fresh terminal when the pane
// comes back on screen. Those same queries, answered a second time on replay,
// send their answers to the shell, so stray characters land at the prompt. None
// of these sequences draw anything, so dropping them from the REPLAYED bytes
// leaves the
// screen identical while stopping the second answer. Live output and the
// person's own typing never pass through here.

const ESC = 0x1b
const BEL = 0x07
const BACKSLASH = 0x5c // the second byte of ST, `ESC \`
const QUESTION = 0x3f
const EMPTY = new Uint8Array(0)

// A never-terminated OSC/DCS would otherwise grow the carry without bound. Past
// this we give up, treat what we held as ordinary bytes and write it.
const MAX_CARRY = 4096

const REPORTING_WINDOW_OPS = new Set([11, 13, 14, 15, 16, 18, 19, 20, 21])

/** Does the output of a CSI sequence ask the terminal for a reply? */
function csiIsQuery(seq: Uint8Array): boolean {
  // seq runs from just after `ESC [` through the final byte (0x40–0x7e).
  const final = seq[seq.length - 1]
  const params = seq.subarray(0, seq.length - 1)
  const has = (b: number) => params.includes(b)
  switch (final) {
    case 0x6e: // n  — DSR (incl. `ESC [ ? ... n`)
    case 0x63: // c  — DA, primary/secondary/tertiary
      return true
    case 0x70: // p  — DECRQM is `ESC [ ... $ p`
      return has(0x24)
    case 0x71: // q  — XTVERSION is `ESC [ > q`
      return has(0x3e)
    case 0x74: {
      // t — window ops; only the report forms answer. First param decides.
      let value = 0
      let seen = false
      for (const b of params) {
        if (b >= 0x30 && b <= 0x39) {
          value = value * 10 + (b - 0x30)
          seen = true
        } else break
      }
      return seen && REPORTING_WINDOW_OPS.has(value)
    }
    default:
      return false
  }
}

/** Does a DCS sequence ask for a reply? DECRQSS `$ q` or XTGETTCAP `+ q`. */
function dcsIsQuery(body: Uint8Array): boolean {
  // body runs from just after `ESC P` up to (not including) the terminator.
  return body.length >= 2 && (body[0] === 0x24 || body[0] === 0x2b) && body[1] === 0x71
}

/** Does an OSC sequence ask for a reply? An OSC 4/10/11/12 carrying `?`. */
function oscIsQuery(body: Uint8Array): boolean {
  // body runs from just after `ESC ]` up to (not including) the terminator.
  let ps = 0
  let seen = false
  for (let i = 0; i < body.length && body[i] !== 0x3b; i++) {
    if (body[i] >= 0x30 && body[i] <= 0x39) {
      ps = ps * 10 + (body[i] - 0x30)
      seen = true
    } else return false
  }
  if (!seen) return false
  if (ps !== 4 && ps !== 10 && ps !== 11 && ps !== 12) return false
  return body.includes(QUESTION)
}

interface ScannedSequence {
  /** The index just past the sequence. */
  readonly next: number
  /** The sequence asks for a reply and should be dropped. */
  readonly drop: boolean
  /** The sequence runs past the end of the buffer; wait for more bytes. */
  readonly incomplete: boolean
}

/** Classify the escape sequence that starts at `i` (where `buf[i]` is ESC). */
function scanSequence(buf: Uint8Array, i: number): ScannedSequence {
  if (i + 1 >= buf.length) return { next: i, drop: false, incomplete: true }
  const intro = buf[i + 1]
  if (intro === 0x5b) {
    // CSI: params/intermediates in 0x20–0x3f, then a final in 0x40–0x7e.
    let j = i + 2
    while (j < buf.length && buf[j] >= 0x20 && buf[j] <= 0x3f) j++
    if (j >= buf.length) return { next: i, drop: false, incomplete: true }
    return { next: j + 1, drop: csiIsQuery(buf.subarray(i + 2, j + 1)), incomplete: false }
  }
  if (intro === 0x50 || intro === 0x5d) {
    // DCS (`ESC P`) or OSC (`ESC ]`): run to ST (`ESC \`) or BEL.
    const term = findStringTerminator(buf, i + 2)
    if (term.end < 0) return { next: i, drop: false, incomplete: true }
    const body = buf.subarray(i + 2, term.bodyEnd)
    const drop = intro === 0x50 ? dcsIsQuery(body) : oscIsQuery(body)
    return { next: term.end, drop, incomplete: false }
  }
  // Any other ESC sequence (charset, cursor save, …) draws or sets state; keep
  // ESC and let the rest copy through as ordinary bytes.
  return { next: i + 1, drop: false, incomplete: false }
}

export interface ReplayFilterResult {
  /** Bytes safe to write to the terminal now. */
  readonly output: Uint8Array
  /** A trailing, not-yet-complete sequence to pass back on the next call. */
  readonly carry: Uint8Array
}

/**
 * Drop the reply-soliciting sequences from a run of REPLAYED terminal output.
 *
 * Pass the previous call's `carry` back in so a sequence split across two
 * replayed writes is still recognised. When the replay ends with a non-empty
 * carry — a query split across the last replayed frame and the first live one —
 * hand both to {@link resolveReplayCarry}, not back to here.
 */
export function filterReplayedQueries(
  carry: Uint8Array,
  data: Uint8Array,
): ReplayFilterResult {
  const buf = carry.length ? concat(carry, data) : data
  const out: number[] = []
  let i = 0
  while (i < buf.length) {
    if (buf[i] !== ESC) {
      out.push(buf[i])
      i++
      continue
    }
    const seq = scanSequence(buf, i)
    if (seq.incomplete) return hold(out, buf, i)
    if (!seq.drop) for (let k = i; k < seq.next; k++) out.push(buf[k])
    i = seq.next
  }
  return { output: Uint8Array.from(out), carry: EMPTY }
}

/**
 * Finish a replay that stopped part-way through a sequence. `carry` is that
 * unfinished sequence (from the last replayed frame); `data` is the first live
 * output. Only the carried sequence is classified — dropped if it is a query —
 * and everything after it is live again and passes through untouched, so a live
 * program's own queries are still answered.
 */
export function resolveReplayCarry(
  carry: Uint8Array,
  data: Uint8Array,
): ReplayFilterResult {
  const buf = concat(carry, data)
  const seq = scanSequence(buf, 0)
  if (seq.incomplete) {
    if (buf.length > MAX_CARRY) return { output: buf, carry: EMPTY }
    return { output: EMPTY, carry: buf }
  }
  const head = seq.drop ? EMPTY : buf.subarray(0, seq.next)
  const rest = buf.subarray(seq.next)
  return { output: concat(head, rest), carry: EMPTY }
}

/** Keep what we have and carry the unfinished tail — unless it is too long. */
function hold(out: number[], buf: Uint8Array, from: number): ReplayFilterResult {
  const tail = buf.subarray(from)
  if (tail.length > MAX_CARRY) {
    for (const b of tail) out.push(b)
    return { output: Uint8Array.from(out), carry: EMPTY }
  }
  return { output: Uint8Array.from(out), carry: Uint8Array.from(tail) }
}

/**
 * Find the end of a string-terminated sequence (DCS/OSC) starting at `from`.
 * Returns the index just past the terminator (`end`) and the index where the
 * body stops (`bodyEnd`), or end = -1 if no terminator is present yet.
 */
function findStringTerminator(
  buf: Uint8Array,
  from: number,
): { end: number; bodyEnd: number } {
  for (let k = from; k < buf.length; k++) {
    if (buf[k] === BEL) return { end: k + 1, bodyEnd: k }
    if (buf[k] === ESC) {
      if (k + 1 >= buf.length) return { end: -1, bodyEnd: -1 }
      if (buf[k + 1] === BACKSLASH) return { end: k + 2, bodyEnd: k }
    }
  }
  return { end: -1, bodyEnd: -1 }
}

function concat(a: Uint8Array, b: Uint8Array): Uint8Array {
  if (a.length === 0) return b
  if (b.length === 0) return a
  const out = new Uint8Array(a.length + b.length)
  out.set(a, 0)
  out.set(b, a.length)
  return out
}
