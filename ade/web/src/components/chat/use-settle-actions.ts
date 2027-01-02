import { useCallback, useEffect, useMemo, useRef } from 'react'
import type { ChatPinning } from '@/hooks/use-chat-pinning'
import type { ChatSettling, ChatSnoozing } from '@/hooks/use-chat-placement'
import { unsentPreview } from '@/hooks/use-unsent-rows'
import { isChildSession } from '@/lib/archive-calls'
import { settledChats, settleViews, workingChats } from '@/lib/chat-settled'
import { asleepChats, mainChatOf, snoozeBefore } from '@/lib/chat-snooze'
import { errText } from '@/lib/errors'
import { tellListFailure, tellStayed } from '@/lib/list-failure'
import { usePinnedConversations } from '@/lib/pinned-conversations'
import { offerUndo } from '@/lib/undo-offers'
import type { Conversation } from '@/types/chat'
import { nextAwakeChat, type SnoozeOrigin } from './use-snooze-actions'

interface SettleOrigin extends SnoozeOrigin {
  /** One group menu action has its own Undo, including chats still at work. */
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
  openId,
  onLeave,
}: {
  pinning?: ChatPinning
  settling: ChatSettling
  snoozing: ChatSnoozing
  conversations: readonly Conversation[]
  /** The chat that is open beside the list. */
  openId: string | null
  /** The open chat is settled now: open this one, or a new one without. */
  onLeave: (next: string | undefined) => void
}): SettleActions {
  const { pinned } = usePinnedConversations(pinning)
  const latest = useRef({ conversations, pinned, openId, onLeave, snoozing })
  useEffect(() => {
    latest.current = { conversations, pinned, openId, onLeave, snoozing }
  })
  /** What was asked for each chat last: only that one goes on from its end. */
  const wishes = useRef(new Map<string, symbol>())
  /** Since when each is settled by what was done here last, undos included. */
  const ours = useRef(new Map<string, number | undefined>())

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
      for (const id of ids) wishes.current.set(id, mine)
      let answered = false
      const undo = (id: string) => {
        const at = now(id)?.at
        // It opened by itself meanwhile, which is all that was to be undone.
        if (answered && to && at === undefined) return
        if (answered && at !== ours.current.get(id)) {
          tellStayed(titleOf(id), 'it was settled or reopened elsewhere since')
          return
        }
        wishes.current.set(id, Symbol('undo'))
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
      const refused = new Set(failed.map(({ id }) => id))
      return ids.filter(
        (id) => !refused.has(id) && wishes.current.get(id) === mine,
      )
    },
    [set, now],
  )

  const settle = useCallback(
    async (ids: readonly string[], from: SettleOrigin = {}) => {
      const { conversations: before, pinned } = latest.current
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
      const list =
        from.order ??
        before
          .filter((c) => !c.draft && !isChildSession(c))
          .sort((a, b) => b.updatedAt - a.updatedAt)
          .map((c) => c.id)
      const gone = new Set(
        await change(
          ids.filter((id) => !holds.has(id)),
          true,
          from,
          message,
        ),
      )
      const { conversations, openId, onLeave } = latest.current
      const byId = new Map(conversations.map((c) => [c.id, c]))
      const open = openId === null ? undefined : byId.get(openId)
      if (!open) return
      const { id } = mainChatOf(open, byId)
      // Reopened in the same moment, or it goes on by now: it stays open.
      if (!gone.has(id) || !now(id)) return
      const settled = settledChats(conversations)
      if (byId.get(id)?.settled && !settled.has(id)) return
      const asleep = asleepChats(conversations, Date.now())
      onLeave(
        nextAwakeChat(
          list,
          gone,
          (id) => byId.has(id) && !asleep.has(id) && !settled.has(id),
        ),
      )
    },
    [change, now],
  )

  return useMemo(
    () => ({
      available,
      settle: (ids, from) => void settle(ids, from),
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
