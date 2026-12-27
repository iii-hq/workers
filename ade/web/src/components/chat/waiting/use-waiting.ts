import { useCallback, useEffect, useRef, useState } from 'react'
import type { ChatBackend } from '@/lib/backend/types'
import { errText } from '@/lib/errors'
import {
  isCommand,
  readAgainIn,
  type WaitingEntry,
  type WaitingList,
} from './waiting-list'

/** How long a reading that failed waits for the next one, at first and at most. */
const TRY_AGAIN_MS = 5_000
const TRY_AGAIN_AT_MOST_MS = 60_000
/** The longest a timer can wait. */
const LONGEST_MS = 2 ** 31 - 1
/** A Stop that changed nothing by then can be pressed again. */
const STOP_PENDING_MS = 10_000

export interface Waiting {
  list: WaitingList | null
  /** Nobody could read it yet: that isn't nothing. */
  unread: boolean
  /** Its commands can't be read, though it had some or a shell is there that
   *  names them. */
  lostCommands: boolean
  /** The entries a Stop is out for. */
  stopping: ReadonlySet<string>
  /** Why the last Stop did nothing, and what it was meant for. */
  stopError: { id: string; why: string } | null
  readAgain: () => Promise<void>
  /** Resolves to why it did nothing, if so. */
  stop: (
    entries: readonly WaitingEntry[],
    asked?: boolean,
  ) => Promise<string | undefined>
}

/** The same but for the clock: nothing to draw again. */
const isSame = (a: WaitingList, b: WaitingList) =>
  Math.abs(a.skewMs - b.skewMs) < 1_000 &&
  JSON.stringify([a.entries, a.unknown, a.turnStartedMs]) ===
    JSON.stringify([b.entries, b.unknown, b.turnStartedMs])

const NONE: ReadonlySet<string> = new Set()
/** The worker's own words, without the names of the functions it came through. */
const reasonOf = (error: unknown) =>
  errText(error).replace(
    /^(?:(?:harness\/\w+|[\w.-]+(?:::[\w.-]+)+|handler error|remote error \([^)]*\)): )+/,
    '',
  )

/**
 * What the chat waits for, as the harness lists it: read when the chat opens,
 * when the harness rings, and a few times when something in it should have ended
 * by now or could not be read.
 */
export function useWaiting({
  conversationId,
  enabled,
  namesCommands = false,
  waitingList,
  onWaitingChanged,
  stopWaiting,
}: {
  conversationId: string
  enabled: boolean
  /** A shell is there that can name a chat's commands. */
  namesCommands?: boolean
  waitingList: ChatBackend['waitingList']
  onWaitingChanged: ChatBackend['onWaitingChanged']
  stopWaiting: ChatBackend['stopWaiting']
}): Waiting {
  const [known, setKnown] = useState<{
    of: string
    list: WaitingList
    lostCommands: boolean
  } | null>(null)
  const [unread, setUnread] = useState(false)
  const [stopping, setStopping] = useState(NONE)
  const [stopError, setStopError] = useState<Waiting['stopError']>(null)
  const readNow = useRef<() => Promise<void>>(async () => {})

  useEffect(() => {
    setUnread(false)
    setStopping(NONE)
    setStopError(null)
    if (!enabled || !waitingList) {
      setKnown(null)
      return
    }
    let left = false
    let reading = false
    let rung = false
    let hadCommands = false
    let failed = 0
    /** The last list, and how often in a row a timer brought the same. */
    let last: WaitingList | null = null
    let tries = 0
    let timer: ReturnType<typeof setTimeout> | undefined
    const lookAgainIn = (ms: number) => {
      timer = setTimeout(
        () => {
          // A tab nobody sees asks nobody; it reads when it is seen again.
          if (document.hidden) lookAgainIn(TRY_AGAIN_MS)
          else void read(true)
        },
        Math.min(ms, LONGEST_MS),
      )
    }
    const read = async (byTimer = false) => {
      if (reading) {
        rung = true
        return
      }
      reading = true
      rung = false
      clearTimeout(timer)
      const list = await waitingList(conversationId).catch(() => null)
      reading = false
      if (left) return
      // A failed reading says nothing: what was known stays, and is read again.
      failed = list ? 0 : failed + 1
      setUnread(!list)
      if (list) {
        tries = byTimer && last && isSame(last, list) ? tries + 1 : 0
        last = list
        hadCommands = list.unknown.includes('commands')
          ? hadCommands
          : list.entries.some(isCommand)
        const lostCommands =
          (hadCommands || namesCommands) && list.unknown.includes('commands')
        setKnown((now) =>
          now?.of === conversationId &&
          now.lostCommands === lostCommands &&
          isSame(now.list, list)
            ? now
            : { of: conversationId, list, lostCommands },
        )
        const there = new Set(list.entries.map((entry) => entry.id))
        setStopping((now) => {
          const still = [...now].filter((id) => there.has(id))
          return still.length === now.size ? now : new Set(still)
        })
        // What it was about has ended after all.
        setStopError((now) => (now && there.has(now.id) ? now : null))
      }
      if (rung) void read()
      else {
        const next = list
          ? readAgainIn(
              list,
              Date.now() + list.skewMs,
              hadCommands || namesCommands,
              tries,
            )
          : Math.min(TRY_AGAIN_MS * 2 ** (failed - 1), TRY_AGAIN_AT_MOST_MS)
        if (next !== null) lookAgainIn(next)
      }
    }
    readNow.current = () => read()
    void read()
    const off = onWaitingChanged?.(conversationId, () => void read())
    return () => {
      left = true
      clearTimeout(timer)
      off?.()
    }
  }, [conversationId, enabled, namesCommands, waitingList, onWaitingChanged])

  const stop = useCallback(
    async (entries: readonly WaitingEntry[], asked = false) => {
      if (!stopWaiting || entries.length === 0) return
      const ids = entries.map((entry) => entry.id)
      setStopError(null)
      setStopping((now) => new Set([...now, ...ids]))
      const giveBack = (gone: readonly string[]) =>
        setStopping(
          (now) => new Set([...now].filter((id) => !gone.includes(id))),
        )
      const failed: { id: string; why: string }[] = []
      const ended: string[] = []
      await Promise.all(
        ids.map((id) =>
          stopWaiting(conversationId, id, asked).then(
            (stopped) => {
              if (!stopped) ended.push(id)
            },
            (error: unknown) => {
              failed.push({ id, why: reasonOf(error) })
            },
          ),
        ),
      )
      // Nothing was left to stop: the next reading takes it out.
      if (ended.length > 0) giveBack(ended)
      if (failed.length > 0) {
        giveBack(failed.map(({ id }) => id))
        setStopError(failed[0])
      }
      void readNow.current()
      setTimeout(() => giveBack(ids), STOP_PENDING_MS)
      return failed[0]?.why
    },
    [conversationId, stopWaiting],
  )

  const readAgain = useCallback(() => readNow.current(), [])

  return {
    list: known?.of === conversationId ? known.list : null,
    unread: unread && known?.of !== conversationId,
    lostCommands: known?.of === conversationId && known.lostCommands,
    stopping,
    stopError,
    readAgain,
    stop,
  }
}
