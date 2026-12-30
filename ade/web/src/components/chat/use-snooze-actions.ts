import { useCallback, useEffect, useMemo, useRef } from 'react'
import type { ChatSnoozing, SnoozeWish } from '@/hooks/use-chat-placement'
import { isChildSession } from '@/lib/archive-calls'
import {
  approvalHolds,
  asksAfter,
  asleepChats,
  snoozeBefore,
} from '@/lib/chat-snooze'
import { errText } from '@/lib/errors'
import { tellListFailure, tellStayed } from '@/lib/list-failure'
import { offerUndo } from '@/lib/undo-offers'
import type { Conversation } from '@/types/chat'
import type { GoOn } from './use-go-on'

/** Putting chats to sleep and waking them, with a few seconds to take it back. */
export interface SnoozeActions {
  available: boolean
  snooze: (
    ids: readonly string[],
    to: { until?: number },
    from?: SnoozeOrigin,
  ) => void
  wake: (ids: readonly string[], from?: SnoozeOrigin) => void
}

/** Where it was asked for. */
export interface SnoozeOrigin {
  /** The main chats as the list shows them, for the one to open next. */
  order?: readonly string[]
  /** By a control the keyboard was on, which goes with its row: focus Undo. */
  keyboard?: boolean
}

const chats = (count: number, done: string) =>
  count === 1 ? `Chat ${done}` : `${count} chats ${done}`

export function useSnoozeActions({
  snoozing: { available, set, now },
  conversations,
  goOn,
}: {
  snoozing: ChatSnoozing
  /** The list's chats, with what waits on the person. */
  conversations: readonly Conversation[]
  /** Leaves the open chat when it is one of those that go to sleep. */
  goOn: GoOn
}): SnoozeActions {
  const latest = useRef({ conversations })
  useEffect(() => {
    latest.current = { conversations }
  })

  const run = useCallback(
    async (ids: readonly string[], done: string, to: SnoozeWish) => {
      const titles = new Map(
        latest.current.conversations.map((c) => [c.id, c.title]),
      )
      const results = await Promise.all(
        ids.map(async (id) => ({ id, ...(await set(id, to)) })),
      )
      const failed = results.filter((result) => result.error !== undefined)
      if (failed.length > 0)
        tellListFailure(
          failed.length === 1 && ids.length === 1
            ? `The chat was not ${done}: ${errText(failed[0].error)}`
            : `Not ${done}: ${failed.map(({ id }) => `“${titles.get(id)}”`).join(', ')} (${errText(failed[0].error)})`,
        )
      return new Set(failed.map(({ id }) => id))
    },
    [set],
  )

  /**
   * Do it at once, offer the way back, and take the offer away if it fails.
   * An undo goes back only from what this did: whatever happened to the chat
   * since is newer. Answers with those the engine refused.
   */
  const change = useCallback(
    async (
      ids: readonly string[],
      kind: 'snooze' | 'wake',
      to: SnoozeWish,
      focus = false,
    ) => {
      const began = Date.now()
      const asleep = asleepChats(latest.current.conversations, began)
      const done = kind === 'snooze' ? 'snoozed' : 'woken'
      /** Once the engine answered: when each snooze began, by its clock. */
      let left: ReadonlyMap<string, number | undefined> | undefined
      const undo = (id: string) => {
        const back = snoozeBefore(asleep.get(id), Date.now())
        const asleepNow = now(id)
        // It woke by itself meanwhile, which is all that was to be undone.
        if (left && !back && !asleepNow) return
        const { conversations } = latest.current
        const why =
          left && asleepNow?.at !== left.get(id)
            ? 'it was snoozed or woken elsewhere since'
            : back && asksAfter(conversations, id, left?.get(id) ?? began)
              ? 'it needs you now'
              : null
        if (why) {
          tellStayed(conversations.find((c) => c.id === id)?.title ?? '', why)
          return
        }
        void run([id], back ? 'snoozed again' : 'woken', back)
      }
      const offers = new Map(
        ids.map((id) => [
          id,
          offerUndo({
            kind,
            focus,
            summary: (count) => chats(count, done),
            undo: () => undo(id),
          }),
        ]),
      )
      const failed = await run(ids, done, to)
      for (const id of failed) offers.get(id)?.()
      left = new Map(ids.map((id) => [id, now(id)?.at]))
      return failed
    },
    [run, now],
  )

  const snooze = useCallback(
    (
      ids: readonly string[],
      to: { until?: number },
      { order, keyboard }: SnoozeOrigin = {},
    ) => {
      const { conversations: before } = latest.current
      const holds = approvalHolds(before)
      const held = before.filter((c) => ids.includes(c.id) && holds.has(c.id))
      tellListFailure(
        held.length === 0
          ? null
          : `Not snoozed: ${held.map((c) => `“${c.title}”`).join(', ')} ${held.length === 1 ? 'needs' : 'need'} your approval first`,
      )
      const list =
        order ??
        before
          .filter((c) => !c.draft && !isChildSession(c))
          .sort((a, b) => b.updatedAt - a.updatedAt)
          .map((c) => c.id)
      const going = ids.filter((id) => !holds.has(id))
      const failed = change(going, 'snooze', to, keyboard)
      goOn(
        new Map(going.map((id) => [id, failed.then((f) => f.has(id))])),
        list,
      )
    },
    [change, goOn],
  )

  return useMemo(
    () => ({
      available,
      snooze,
      wake: (ids, from) => {
        tellListFailure(null)
        void change(ids, 'wake', null, from?.keyboard)
      },
    }),
    [available, snooze, change],
  )
}
