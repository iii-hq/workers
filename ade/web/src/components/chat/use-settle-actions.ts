import { useCallback, useEffect, useMemo, useRef } from 'react'
import type { ChatPinning } from '@/hooks/use-chat-pinning'
import type { ChatSettling, ChatSnoozing } from '@/hooks/use-chat-placement'
import { unsentPreview } from '@/hooks/use-unsent-rows'
import { settleViews, workingChats } from '@/lib/chat-settled'
import { asleepChats, snoozeBefore } from '@/lib/chat-snooze'
import { errText } from '@/lib/errors'
import { tellListFailure, tellStayed } from '@/lib/list-failure'
import { usePinnedConversations } from '@/lib/pinned-conversations'
import { offerUndo } from '@/lib/undo-offers'
import type { Conversation } from '@/types/chat'
import type { GoOn } from './use-go-on'
import type { SnoozeOrigin } from './use-snooze-actions'

interface SettleOrigin extends SnoozeOrigin {
  /** One menu action for several has its own Undo, those still at work included. */
  group?: boolean
}

/** Settling chats and opening them again, with a few seconds to take it back. */
export interface SettleActions {
  available: boolean
  settle: (ids: readonly string[], from?: SettleOrigin) => void
  reopen: (ids: readonly string[], from?: SettleOrigin) => void
  isSettled: (id: string) => boolean
  /** Settle one that was settled before what is being undone; nothing is
   *  offered for it. */
  again: (id: string) => void
}

const chats = (count: number, done: string) =>
  count === 1 ? `Chat ${done}` : `${count} chats ${done}`
const chatsSoon = (count: number) =>
  count === 1
    ? 'Settles when it’s done'
    : `${count} chats settle when they’re done`

function stayed(held: readonly { reason: string }[]) {
  const counts = new Map<string, number>()
  for (const { reason } of held)
    counts.set(reason, (counts.get(reason) ?? 0) + 1)
  const why = [...counts].map(([reason, count]) =>
    count === 1 && reason === 'with drafts'
      ? '1 with a draft'
      : `${count} ${reason}`,
  )
  return `${held.length} stayed open (${why.join(', ')})`
}

export function useSettleActions({
  pinning,
  settling: { available, set, now },
  snoozing,
  conversations,
  listOrder,
  goOn,
}: {
  pinning?: ChatPinning
  settling: ChatSettling
  snoozing: ChatSnoozing
  conversations: readonly Conversation[]
  /** The main chats as the list shows them, or would. */
  listOrder: () => readonly string[]
  /** Leaves the open chat when it is one of those that are settled. */
  goOn: GoOn
}): SettleActions {
  const { pinned } = usePinnedConversations(pinning)
  const latest = useRef({ conversations, pinned, listOrder, snoozing })
  useEffect(() => {
    latest.current = { conversations, pinned, listOrder, snoozing }
  })
  /** Since when each is settled by what was done here last, undos included. */
  const ours = useRef(new Map<string, number | undefined>())

  /** Answers with those the engine refused. */
  const change = useCallback(
    async (
      ids: readonly string[],
      to: boolean,
      { keyboard, group }: SettleOrigin = {},
      stayedOpen?: string | null,
    ) => {
      const { conversations } = latest.current
      const done = to ? 'settled' : 'reopened'
      const asleep = asleepChats(conversations, Date.now())
      const working = to ? workingChats(conversations) : new Set<string>()
      const titleOf = (id: string) =>
        latest.current.conversations.find((c) => c.id === id)?.title ?? ''
      const mine = Symbol(done)
      let answered = false
      const undo = (id: string) => {
        const at = now(id)?.at
        // It opened by itself meanwhile, which is all that was to be undone.
        if (answered && to && at === undefined) return
        if (answered && at !== ours.current.get(id)) {
          tellStayed(titleOf(id), 'it was settled or reopened elsewhere since')
          return
        }
        // Settling ended its snooze; putting it to sleep opens it.
        const slept = to ? snoozeBefore(asleep.get(id), Date.now()) : null
        // Not before the engine has settled it, which would end the snooze.
        const back = slept
          ? calls.then(() => latest.current.snoozing.set(id, slept))
          : set(id, !to)
        // Undone again before the engine has answered, it is still ours.
        ours.current.set(id, now(id)?.at)
        void back.then(({ error }) => {
          ours.current.set(id, now(id)?.at)
          if (error !== undefined)
            tellListFailure(`This was not undone: ${errText(error)}`)
        })
      }
      const offers = new Map<string, () => void>()
      let soon = 0
      for (const id of ids) {
        const later = working.has(id)
        if (later) soon++
        const kind = !to ? 'reopen' : later ? 'settle-soon' : 'settle'
        offers.set(
          id,
          offerUndo({
            kind: group ? mine : kind,
            focus: keyboard,
            summary: (count) => {
              if (group && soon > 0 && soon < count)
                return `${count - soon} settled, ${soon} when done`
              return later ? chatsSoon(count) : chats(count, done)
            },
            undo: () => undo(id),
          }),
        )
      }
      const calls = Promise.all(
        ids.map(async (id) => ({ id, ...(await set(id, to)) })),
      )
      const results = await calls
      const failed = results.filter(({ error }) => error !== undefined)
      if (failed.length > 0)
        tellListFailure(
          group
            ? [
                stayedOpen,
                `${failed.length} could not be ${done} (${errText(failed[0].error)})`,
              ]
                .filter(Boolean)
                .join('. ')
            : failed.length === 1 && ids.length === 1
              ? `The chat was not ${done}: ${errText(failed[0].error)}`
              : `Not ${done}: ${failed.map(({ id }) => `“${titleOf(id)}”`).join(', ')} (${errText(failed[0].error)})`,
        )
      for (const { id } of failed) {
        if (working.has(id)) soon--
        offers.get(id)?.()
      }
      for (const id of ids) ours.current.set(id, now(id)?.at)
      answered = true
      return new Set(failed.map(({ id }) => id))
    },
    [set, now],
  )

  const settle = useCallback(
    (ids: readonly string[], from: SettleOrigin = {}) => {
      const { conversations: before, pinned, listOrder } = latest.current
      const viewOf = settleViews(before, pinned)
      const wanted = new Set(ids)
      const held = before.flatMap((c) => {
        if (!wanted.has(c.id)) return []
        const { state, note } = viewOf(c)
        if (state === 'held') {
          const reason = pinned.has(c.id) ? 'pinned' : 'waiting for you'
          return [{ id: c.id, title: c.title, note, reason }]
        }
        if (from.group && (c.draft || unsentPreview(c)))
          return [{ id: c.id, title: c.title, note, reason: 'with drafts' }]
        return []
      })
      const message =
        held.length === 0
          ? null
          : from.group
            ? stayed(held)
            : `Not settled: ${held.map((c) => `“${c.title}” (${c.note})`).join(', ')}`
      tellListFailure(message)
      const holds = new Set(held.map((c) => c.id))
      // Read now: the chats it is about leave the list with the call.
      const list = from.order ?? listOrder()
      const going = ids.filter((id) => !holds.has(id))
      const failed = change(going, true, from, message)
      // One at work settles when it is done, and stays open until then.
      const working = workingChats(before)
      goOn(
        new Map(
          going
            .filter((id) => !working.has(id))
            .map((id) => [id, failed.then((f) => f.has(id))]),
        ),
        list,
      )
    },
    [change, goOn],
  )

  return useMemo(
    () => ({
      available,
      settle,
      reopen: (ids, from) => {
        tellListFailure(null)
        void change(ids, false, from)
      },
      isSettled: (id) => now(id) !== undefined,
      again: (id) => {
        const done = set(id, true)
        ours.current.set(id, now(id)?.at)
        void done.then(({ error }) => {
          ours.current.set(id, now(id)?.at)
          if (error !== undefined)
            tellListFailure(`The chat was not settled: ${errText(error)}`)
        })
      },
    }),
    [available, settle, change, now, set],
  )
}
