import {
  type Dispatch,
  type SetStateAction,
  useCallback,
  useRef,
  useState,
} from 'react'
import type { Attachment, UserMessage } from '@/types/chat'

export type QueuedEditPayload = { text: string; attachments: Attachment[] }

/** Why an edit (or an untouched original) came back to the composer. `unsure`:
 *  an edit that may have been saved all the same. */
export type KeptReason = 'edit' | 'original' | 'unsure'

export interface QueuedEditsOptions {
  conversationId: string
  /**
   * The harness holds this message whether it is edited or not, so no step can
   * take it: it stays in the queue while it is browsed, leaves it only with an
   * edit, and is paused as before after that.
   */
  isPaused?: (id: string) => boolean
  /**
   * Rewrites a paused message where it stands: sent as a new one, it would
   * take the other paused ones along. Resolves to whether it was still there,
   * rejects when nobody can tell; `undefined` when this edit can only be sent.
   */
  editPaused?: (
    conversationId: string,
    id: string,
    payload: QueuedEditPayload,
  ) => Promise<boolean> | undefined
  /**
   * `harness::hold_queued`: hold the message at its place in the queue while it is
   * edited (`true`), or let it go on. Resolves to whether it is held. Absent with an
   * older harness: the message is taken out of the queue for the edit then.
   */
  holdQueued?: (
    conversationId: string,
    id: string,
    held: boolean,
  ) => Promise<boolean>
  /** `harness::unqueue`: true only when the message left the queue unsent. */
  removeQueued?: (conversationId: string, id: string) => Promise<boolean>
  /**
   * `harness::status` → `queued`: used to settle an unqueue whose answer was
   * lost (the call rejected, but the removal may have committed).
   */
  listQueued?: (conversationId: string) => Promise<readonly { id: string }[]>
  /** A message this tab did not queue, as the harness has it. */
  storedOriginal?: (id: string) => QueuedEditPayload | undefined
  /** This tab's queued drafts (read at settle time, not at render). */
  queuedDraftsRef: { readonly current: readonly UserMessage[] }
  setQueuedDrafts: Dispatch<SetStateAction<UserMessage[]>>
  /**
   * Send a message the usual way (queued if the turn is still running).
   * `reason` says whether it is the person's edit or the untouched original
   * of the message `id`.
   */
  send: (payload: QueuedEditPayload, reason: KeptReason, id: string) => void
  /** False while the chat cannot send (no model, setup missing, switching), or
   *  this message must not go out by itself now. */
  canSend: (id: string) => boolean
  /** Put a payload into the chat's composer draft so nothing is lost. */
  keepAsDraft: (
    conversationId: string,
    payload: QueuedEditPayload,
    reason: KeptReason,
    id: string,
  ) => void
  /** The edit of this message is over: saved, given up, or in the draft. */
  onSettled?: (id: string) => void
  /** A warning notice in the chat. */
  warn: (conversationId: string, text: string) => void
}

function sameAttachments(a: readonly Attachment[], b: readonly Attachment[]) {
  return a.length === b.length && a.every((item, i) => item.id === b[i]?.id)
}

function samePayload(a: QueuedEditPayload, b: QueuedEditPayload) {
  return (
    a.text.trim() === b.text.trim() &&
    sameAttachments(a.attachments, b.attachments)
  )
}

/**
 * Where opening the message left it: `kept` (held in the queue, which has it until
 * the edit is saved), or, taken out of it, `removed` (out of the queue, the
 * composer holds the only copy), `queued` (still queued or already
 * delivered, so the composer must not send it), or `unknown` (the call
 * failed and the queue could not prove the message is still there; it may
 * have been removed with the answer lost, so it is kept, never resent).
 */
type Outcome = 'kept' | 'removed' | 'queued' | 'unknown'

/** One browse's claim on a message: only the newest may let go of it. */
interface Hold {
  token: number
  /** The Stop count when the hold began; a Stop since means no auto-send. */
  stops: number
}

/**
 * Editing a queued message. Browsing into one (↑) holds it in the harness's
 * queue (`reserve`), so a step boundary cannot deliver the original while the
 * person is still typing the edit; the edit is saved in its place, and a page
 * that goes away leaves it there, paused. A harness that cannot hold one gives
 * it back instead: from then on the composer has the only copy. Submitting sends the edit (`edit`); leaving
 * it unchanged sends the original back (`release`); a composer that goes
 * away mid-edit leaves it in the chat's draft (`abandon`). An edited message
 * that was taken out is sent anew, and the host puts it back where it stood. A paused one (`isPaused`)
 * is edited in its place and stays paused.
 *
 * `held` is every message the composer holds: browsed now, or whose edit is
 * still settling. Those are no longer queued, so the end-of-turn flush and a
 * Stop's pull-back leave them alone; they leave `held` when they settle.
 * Each browse owns its hold by token, so an older attempt settling late
 * never lets go of a newer one's hold.
 *
 * Nothing is sent twice and nothing is dropped: an edit goes out only once
 * its original is confirmed out of the queue, and an edit that cannot go out
 * (the original already reached the agent, the chat cannot send right now,
 * or a Stop came in between) lands in the composer's draft instead.
 */
export function useQueuedEdits({
  conversationId,
  isPaused,
  editPaused,
  holdQueued,
  removeQueued,
  listQueued,
  storedOriginal,
  queuedDraftsRef,
  setQueuedDrafts,
  send,
  canSend,
  keepAsDraft,
  onSettled,
  warn,
}: QueuedEditsOptions) {
  const [held, setHeld] = useState<ReadonlySet<string>>(() => new Set())
  const holdsRef = useRef(new Map<string, Hold>())
  const nextTokenRef = useRef(0)
  const stopsRef = useRef(0)
  const reservationsRef = useRef(new Map<string, Promise<Outcome>>())
  // What each browsed message said when browsing began, so an edit can be
  // told apart from the original after the queue row has gone.
  const originalsRef = useRef(new Map<string, QueuedEditPayload>())
  // A release still waiting for its reservation to answer. Browsing back
  // into the message before it does adopts the reservation, and the release
  // stands down (see `reserve` and `release`).
  const releasingRef = useRef(
    new Map<string, { reservation: Promise<Outcome> }>(),
  )

  const hold = useCallback((id: string): Hold => {
    const claim = { token: ++nextTokenRef.current, stops: stopsRef.current }
    holdsRef.current.set(id, claim)
    setHeld((current) => {
      if (current.has(id)) return current
      const next = new Set(current)
      next.add(id)
      return next
    })
    return claim
  }, [])
  const onSettledRef = useRef(onSettled)
  onSettledRef.current = onSettled
  // Only the hold's owner lets go; a stale attempt is a no-op.
  const unhold = useCallback((id: string, claim: Hold | undefined) => {
    if (!claim || holdsRef.current.get(id) !== claim) return
    holdsRef.current.delete(id)
    originalsRef.current.delete(id)
    onSettledRef.current?.(id)
    setHeld((current) => {
      if (!current.has(id)) return current
      const next = new Set(current)
      next.delete(id)
      return next
    })
  }, [])
  const drop = useCallback(
    (id: string) =>
      setQueuedDrafts((current) => current.filter((d) => d.id !== id)),
    [setQueuedDrafts],
  )
  const take = useCallback((id: string): Promise<Outcome | null> => {
    const reservation = reservationsRef.current.get(id)
    reservationsRef.current.delete(id)
    return reservation ?? Promise.resolve(null)
  }, [])
  const originalOf = useCallback(
    (id: string): QueuedEditPayload | undefined => {
      const draft = queuedDraftsRef.current.find((d) => d.id === id)
      if (draft) {
        return { text: draft.content, attachments: draft.attachments ?? [] }
      }
      return originalsRef.current.get(id) ?? storedOriginal?.(id)
    },
    [queuedDraftsRef, storedOriginal],
  )
  const deliver = useCallback(
    (
      id: string,
      payload: QueuedEditPayload,
      reason: KeptReason,
      stops: number,
    ) => {
      // A Stop since then: the person asked for nothing more to go out on
      // its own, so it waits in the composer instead.
      const stoppedSince = stops !== stopsRef.current
      if (!stoppedSince && canSend(id)) send(payload, reason, id)
      else keepAsDraft(conversationId, payload, reason, id)
    },
    [canSend, send, keepAsDraft, conversationId],
  )

  // `harness::unqueue`, with a failed call settled against the queue itself:
  // only a queue that still lists the message proves it was not removed.
  const unqueue = useCallback(
    async (id: string): Promise<Outcome> => {
      if (!removeQueued) return 'queued'
      try {
        return (await removeQueued(conversationId, id)) ? 'removed' : 'queued'
      } catch {
        if (!listQueued) return 'unknown'
        try {
          const rows = await listQueued(conversationId)
          return rows.some((row) => row.id === id) ? 'queued' : 'unknown'
        } catch {
          return 'unknown'
        }
      }
    },
    [removeQueued, listQueued, conversationId],
  )

  // Held for the edit until now: the harness goes on with it. A new hold of the
  // same message waits for this, or it could be let go right after it.
  const lettingGoRef = useRef(new Map<string, Promise<void>>())
  const letGo = useCallback(
    (id: string, said = false) => {
      const done = (
        holdQueued?.(conversationId, id, false) ?? Promise.resolve()
      )
        .then(
          () => {},
          () =>
            !said &&
            warn(
              conversationId,
              'could not send the queued message on — it may stay paused in the queue',
            ),
        )
        .then(() => {
          if (lettingGoRef.current.get(id) === done) {
            lettingGoRef.current.delete(id)
          }
        })
      lettingGoRef.current.set(id, done)
    },
    [holdQueued, conversationId, warn],
  )
  // What this page had held for an edit is paused for that alone.
  const ownHoldsRef = useRef(new Set<string>())
  const paused = useCallback(
    (id: string) => !ownHoldsRef.current.has(id) && !!isPaused?.(id),
    [isPaused],
  )
  /** `null` when nobody can tell whether it is held. */
  const keepInQueue = useCallback(
    async (id: string): Promise<boolean | null> => {
      if (!holdQueued) return false
      ownHoldsRef.current.add(id)
      await lettingGoRef.current.get(id)
      try {
        return await holdQueued(conversationId, id, true)
      } catch {
        // Whoever asked is told once, for both.
        letGo(id, true)
        return null
      }
    },
    [holdQueued, conversationId, letGo],
  )

  const reserve = useCallback(
    (id: string): Promise<boolean> => {
      if (!removeQueued) return Promise.resolve(false)
      const claim = hold(id)
      if (!originalsRef.current.has(id)) {
        const original = originalOf(id)
        if (original) originalsRef.current.set(id, original)
      }
      // Paused, it stays in the queue; unless it is on its way out from before:
      // then that request is adopted, or its release would send the original.
      const isOut =
        reservationsRef.current.has(id) || releasingRef.current.has(id)
      if (paused(id) && !isOut) return Promise.resolve(true)
      // One request per message. Browsing back in while the first is still
      // out (↑, ↓, ↑ faster than the harness answers) adopts it: the
      // release that was waiting on it stands down, and no second request
      // goes out to be told the message is "already gone" and clear the
      // editor the person has just re-entered.
      const releasing = releasingRef.current.get(id)
      releasingRef.current.delete(id)
      const existing = reservationsRef.current.get(id) ?? releasing?.reservation
      const reservation =
        existing ??
        keepInQueue(id).then(async (kept): Promise<Outcome> => {
          if (kept) return 'kept'
          if (kept === null) {
            warn(
              conversationId,
              'could not hold the queued message for editing — it is in the queue as it was, or paused there',
            )
            return 'queued'
          }
          const outcome = await unqueue(id)
          if (outcome === 'queued') {
            warn(
              conversationId,
              'that message already reached the agent, so it cannot be edited',
            )
          } else if (outcome === 'unknown') {
            warn(
              conversationId,
              'could not confirm the queued message was taken back for editing — it stays in the composer and will not be sent on its own',
            )
          }
          return outcome
        })
      reservationsRef.current.set(id, reservation)
      // Not taken back: it is still queued, or already went, so the
      // composer does not hold it. An unclear answer stays with the
      // composer, which never resends it unasked.
      return reservation.then((outcome) => {
        if (outcome === 'queued') {
          unhold(id, claim)
          // The next Edit asks again.
          if (reservationsRef.current.get(id) === reservation) {
            reservationsRef.current.delete(id)
          }
        }
        return outcome !== 'queued'
      })
    },
    [
      removeQueued,
      conversationId,
      paused,
      hold,
      unhold,
      warn,
      keepInQueue,
      unqueue,
      originalOf,
    ],
  )

  // Browsing moved on without a change: the original goes back to the agent.
  const release = useCallback(
    (id: string) => {
      const claim = holdsRef.current.get(id)
      const reservation = reservationsRef.current.get(id)
      reservationsRef.current.delete(id)
      if (!reservation) {
        unhold(id, claim)
        return
      }
      const releasing = { reservation }
      releasingRef.current.set(id, releasing)
      void reservation.then((outcome) => {
        // Browsed back in before the answer came: the new browse owns the
        // reservation, and the message stays where it is.
        if (releasingRef.current.get(id) !== releasing) return
        releasingRef.current.delete(id)
        if (outcome === 'kept') letGo(id)
        else if (outcome !== 'queued') {
          const original = originalOf(id)
          drop(id)
          if (original) {
            // An unclear unqueue may have left the original queued: it goes
            // to the draft, never out a second time.
            if (outcome === 'removed') {
              deliver(
                id,
                original,
                'original',
                claim?.stops ?? stopsRef.current,
              )
            } else keepAsDraft(conversationId, original, 'original', id)
          }
        }
        unhold(id, claim)
      })
    },
    [originalOf, drop, letGo, deliver, keepAsDraft, conversationId, unhold],
  )

  // Enter on a browsed message: send the edit (`payload`), or remove the
  // message (`null`, the composer was emptied).
  const edit = useCallback(
    (id: string, payload: QueuedEditPayload | null) => {
      const claim = holdsRef.current.get(id)
      // A Stop before this Enter does not count: the person sends it now.
      const stops = stopsRef.current
      const saved =
        payload && !reservationsRef.current.has(id) && paused(id)
          ? editPaused?.(conversationId, id, payload)
          : undefined
      if (payload && saved) {
        void saved
          .then(
            (there) => {
              if (!there) keepAsDraft(conversationId, payload, 'edit', id)
            },
            () => keepAsDraft(conversationId, payload, 'unsure', id),
          )
          .then(() => unhold(id, claim))
        return
      }
      void take(id).then(async (reserved) => {
        const inPlace =
          payload && reserved === 'kept'
            ? editPaused?.(conversationId, id, payload)
            : undefined
        if (payload && inPlace) {
          const there = await inPlace.catch(() => undefined)
          if (there) {
            // Unless it was opened again meanwhile: that edit lets it go.
            if (holdsRef.current.get(id) === claim) letGo(id)
          } else {
            // It stays paused when nobody can tell: the edit may be in it.
            // One the harness does not change in place still waits there.
            if (there === false && holdsRef.current.get(id) === claim) letGo(id)
            keepAsDraft(
              conversationId,
              payload,
              there === false ? 'edit' : 'unsure',
              id,
            )
          }
          unhold(id, claim)
          return
        }
        // Enter before the reservation landed, or a reservation that said
        // no: the edit may go only once the original is confirmed out.
        const outcome =
          reserved === 'removed' || reserved === 'unknown'
            ? reserved
            : await unqueue(id)
        const original = originalOf(id)
        if (outcome !== 'queued') drop(id)
        unhold(id, claim)
        if (payload === null) return
        if (outcome === 'removed') {
          deliver(id, payload, 'edit', stops)
          return
        }
        if (outcome === 'unknown') {
          // The original may still be queued: the edit waits for the
          // person rather than risk a second delivery.
          keepAsDraft(conversationId, payload, 'edit', id)
          return
        }
        // The original reached the agent (or is still queued); sending the
        // edit too would deliver the message twice. Unless nothing changed,
        // the edit waits in the composer for the person to decide.
        const unchanged =
          original !== undefined && samePayload(original, payload)
        if (!unchanged) keepAsDraft(conversationId, payload, 'edit', id)
      })
    },
    [
      take,
      unqueue,
      conversationId,
      paused,
      editPaused,
      originalOf,
      drop,
      letGo,
      unhold,
      deliver,
      keepAsDraft,
    ],
  )

  // The composer went away (another chat, a remount) mid-edit. If the
  // message was taken out of the queue, the editor held its only copy, so it
  // moves into the chat's draft rather than vanish. If it was never taken
  // back, the original is delivered as queued, and only a changed edit is
  // kept (as a draft, the original is not queued again).
  const abandon = useCallback(
    (
      id: string,
      payload: QueuedEditPayload,
      delivered = false,
      changed = false,
    ) => {
      const claim = holdsRef.current.get(id)
      const original = originalOf(id)
      void take(id).then(async (reserved) => {
        const empty =
          payload.text.trim().length === 0 && payload.attachments.length === 0
        // The chat has the original (`delivered`): only a change is kept. Not when
        // it is this edit that took it out of the queue.
        const nothingNew =
          empty || (original !== undefined && samePayload(original, payload))
        if (delivered && nothingNew && reserved !== 'removed') {
          unhold(id, claim)
          return
        }
        if (reserved === 'kept' && nothingNew) {
          letGo(id)
          unhold(id, claim)
          return
        }
        // A change goes to the draft, so the original must not go out as well.
        const outcome = reserved === 'kept' ? await unqueue(id) : reserved
        if (outcome === 'removed' || outcome === 'unknown') {
          drop(id)
          // An emptied editor is not a decision to remove (that takes
          // Enter), so the original is what comes back.
          const kept = empty && original ? original : payload
          if (kept.text.trim() || kept.attachments.length > 0) {
            keepAsDraft(conversationId, kept, empty ? 'original' : 'edit', id)
          }
        } else if (
          !empty &&
          (changed || (original && !samePayload(original, payload)))
        ) {
          keepAsDraft(conversationId, payload, 'edit', id)
        }
        unhold(id, claim)
      })
    },
    [
      take,
      unqueue,
      originalOf,
      drop,
      letGo,
      keepAsDraft,
      conversationId,
      unhold,
    ],
  )

  // A Stop came in: a release that settles after it puts the original in
  // the draft instead of starting another turn.
  const stopped = useCallback(() => {
    stopsRef.current += 1
  }, [])

  return { held, reserve, release, edit, abandon, stopped }
}
