/**
 * The harness writes its observer notices for the agent that reads them, in
 * its own internals ("observer expired without firing", "binding sub_1 … was
 * RETIRED"). A person reads the same entry in the timeline and the queued
 * strip, so each known notice gets a headline in iii's words — what stopped
 * or failed observing which function — while the full prose stays visible
 * beneath it, untouched, because it says what to do next.
 */

/** Notice kinds for an observer that stopped before it fired. */
const OBSERVER_EXPIRED = 'observer expired without firing'
const OBSERVER_REMOVED = 'observer removed'

/**
 * LEGACY COMPAT — do not remove. Harnesses built before the observer rename
 * wrote these prefixes, and transcripts persist them, so old chats still
 * carry them. Matched alongside the current wording, never emitted.
 */
const LEGACY_OBSERVER_EXPIRED = 'wake expired unfired'
const LEGACY_OBSERVER_REMOVED = 'wake removed'

const EXPIRED_PREFIX = `(?:${OBSERVER_EXPIRED}|${LEGACY_OBSERVER_EXPIRED})`
const REMOVED_PREFIX = `(?:${OBSERVER_REMOVED}|${LEGACY_OBSERVER_REMOVED})`
const LOST = new RegExp(
  `^(?:${EXPIRED_PREFIX}|${REMOVED_PREFIX}):\\s*(.*?)(?:\\s+\\(binding\\b|$)`,
  's',
)
const EXPIRED = new RegExp(`^${EXPIRED_PREFIX}(?::|\\b)`)
const REMOVED = new RegExp(`^${REMOVED_PREFIX}(?::|\\b)`)

const FUNCTION_ID = /`?([\w.-]+(?:::[\w.-]+)+)`?/

/** The function a binding notice observes: only the id after "observing" /
 * "watching" (`source_text`), never the binding's label that may precede it
 * (`` binding sub_1 `ops::ready` observing `state::on-changed` ``) nor one
 * from its reason ("`harness::spawn` is not a target"). */
function watchedFunction(subject: string): string | undefined {
  const watch = /\b(?:observing|watching)\s+/.exec(subject)
  return watch
    ? FUNCTION_ID.exec(subject.slice(watch.index + watch[0].length))?.[1]
    : undefined
}

/**
 * The headline for a harness observer notice, or `undefined` for anything
 * else (a delivered event, a typed message). `text` may keep its
 * `[notification] ` prefix.
 */
export function observerNoticeHeadline(text: string): string | undefined {
  const body = text.replace(/^\[notification\]\s*/, '')
  // "observer expired without firing: `fn` args … (binding sub_1) passed …"
  const lost = LOST.exec(body)
  // "binding sub_1 `label` (was observing `fn`) was RETIRED: why"
  const fn = lost
    ? // A lost observer's subject is its watch alone, function id first.
      FUNCTION_ID.exec(lost[1])?.[1]
    : watchedFunction(
        /^(?:binding|observer) \S+(.*?)\s(?:was RETIRED|is DROPPING fires|fired but was NOT delivered)\b/s.exec(
          body,
        )?.[1] ?? '',
      )
  if (EXPIRED.test(body)) {
    return fn
      ? `Stopped observing ${fn} · expired before it fired`
      : 'Observer expired before it fired'
  }
  if (REMOVED.test(body)) {
    return fn
      ? `Stopped observing ${fn} · removed before it fired`
      : 'Observer removed before it fired'
  }
  if (/^(?:binding|observer) \S+.*\bwas RETIRED\b/.test(body)) {
    return fn ? `Stopped observing ${fn}` : 'Observer retired'
  }
  if (/^(?:binding|observer) \S+.*\bis DROPPING fires\b/.test(body)) {
    return fn
      ? `Observing ${fn} · events are being dropped`
      : 'Observer is dropping events'
  }
  if (/^(?:binding|observer) \S+.*\bfired but was NOT delivered\b/.test(body)) {
    return fn
      ? `Observing ${fn} · fired but not delivered`
      : 'Observer fired but was not delivered'
  }
  return undefined
}
