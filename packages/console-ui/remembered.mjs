/**
 * What `useWorkerLive` last read, in this tab's memory only, so a page has
 * something to show when the person comes back to it. Internal to
 * `@iii-dev/console-ui/hooks`.
 *
 * Each worker's page bundles its own copy of this module and the Console
 * hands them all the same client, so a memory belongs to one page script on
 * one engine client, and goes with the client.
 */

/** How long answers outlive the last page that was open. */
const KEPT_FOR_MS = 60 * 60 * 1000
/** The most answers kept; the one settled longest ago goes first. */
const MOST_ANSWERS = 200

/** Reads are numbered as they start, so a slow one cannot undo a newer one. */
let reads = 0

const memories = new WeakMap()

export function memoryOf(iii) {
  let memory = memories.get(iii)
  if (!memory) {
    memory = createMemory()
    memories.set(iii, memory)
  }
  return memory
}

function createMemory() {
  // key -> { order, answer }, oldest first. `answer: null` marks a refused
  // read: it holds its place, so an older read that answers late stays out.
  const settled = new Map()
  let open = 0
  let closedAt = 0
  let expiry = null
  return {
    /** A page is open: nothing expires until the returned function is called. */
    hold() {
      open += 1
      clearTimeout(expiry)
      expiry = null
      return () => {
        open -= 1
        if (open > 0) return
        closedAt = Date.now()
        expiry = setTimeout(() => {
          expiry = null
          settled.clear()
        }, KEPT_FOR_MS)
      }
    },
    begin: () => ++reads,
    recall(key) {
      // A timer stands still while the computer sleeps; the clock does not.
      if (open === 0 && Date.now() - closedAt >= KEPT_FOR_MS) settled.clear()
      return settled.get(key)?.answer ?? null
    },
    /** Files what read number `order` came to: its answer, or null when it was refused. */
    settle(key, order, answer) {
      const expired = open === 0 && expiry === null
      if (expired || settled.get(key)?.order > order) return
      settled.delete(key)
      settled.set(key, { order, answer })
      if (settled.size > MOST_ANSWERS) settled.delete(settled.keys().next().value)
    },
  }
}

/**
 * Codes of a call nobody answered: it timed out, or its worker is away or
 * went away. `invocation_failed` is not one: there a handler did answer.
 */
const UNANSWERED_CODES = new Set([
  'TIMEOUT',
  'channel_send_failed',
  'function_not_found',
  'invocation_error',
  'invocation_stopped',
])

/** Whether a rejected call reached no answer, so what was read before may still hold. */
export function isUnanswered(err) {
  return typeof err === 'object' && err !== null && UNANSWERED_CODES.has(err.code)
}
