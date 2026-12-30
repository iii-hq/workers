import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { ArchivedConversations } from '@/hooks/use-archived-conversations'
import { errText } from '@/lib/errors'
import { tellListFailure } from '@/lib/list-failure'
import { offerUndo } from '@/lib/undo-offers'

const NOT_NOW_KEY = 'iii-chat-filed-here-not-now'

const saidNotNow = () => {
  try {
    return localStorage.getItem(NOT_NOW_KEY) !== null
  } catch {
    return false
  }
}

/** Filed here again by an undo, while the engine may still have them. */
const onTheirWayBack = new Set<string>()

const chats = (count: number) => (count === 1 ? '1 chat' : `${count} chats`)

export interface FiledHere {
  /** The chats that are there and archived only in this browser. */
  count: number
  /** Those of them that can go: they neither work nor wait for the person. */
  movable: number
  /** They are on their way. */
  moving: boolean
  /** The line about them shows. */
  shown: boolean
  putAway: () => void
  archiveEverywhere: () => Promise<void>
}

/**
 * Chats archived in this browser before the engine's archive was used here.
 * They stay filed here until the person moves them: archived there they leave
 * the list on every device, and what watches for them ends.
 */
export function useFiledHere({
  engine,
  filed,
  held,
  file,
}: {
  engine: ArchivedConversations | undefined
  /** The filed chats that are there, the one filed last first. */
  filed: readonly string[]
  held: (id: string) => boolean
  /** File a chat in this browser, or take it out. */
  file: (id: string, archived: boolean) => void
}): FiledHere {
  const [notNow, setNotNow] = useState(saidNotNow)
  const [moving, setMoving] = useState(false)
  const now = useRef({ held, filed })
  now.current = { held, filed }
  const drawn = useRef(false)
  useEffect(() => {
    drawn.current = true
    return () => {
      drawn.current = false
    }
  }, [])
  const movable = useMemo(() => filed.filter((id) => !held(id)), [filed, held])

  const archiveEverywhere = useCallback(async () => {
    if (!engine) return
    setMoving(true)
    tellListFailure(null)
    const done: string[] = []
    let failed = 0
    let why: unknown
    // One after the other: when the page goes, the rest is still filed here.
    for (const id of movable) {
      // Without the list nobody says any more what works or was taken out.
      if (!drawn.current) break
      // While the others went it began to work or to ask, or was taken out.
      if (now.current.held(id) || !now.current.filed.includes(id)) continue
      const result = await engine.set(id, true)
      if (result?.archived) {
        file(id, false)
        done.push(id)
      } else if (!result || result.error !== undefined) {
        failed += 1
        why ??= result?.error
      }
    }
    setMoving(false)
    if (failed > 0)
      tellListFailure(
        `${chats(failed)} could not be archived everywhere, and ${failed === 1 ? 'is' : 'are'} still archived in this browser${why === undefined ? '.' : `: ${errText(why)}`}`,
      )
    if (done.length === 0) return
    offerUndo({
      kind: 'archive-everywhere',
      summary: () => `${chats(done.length)} archived everywhere`,
      undo: () => {
        // Filed here first, or they would show in the list in between.
        for (const id of [...done].reverse()) {
          onTheirWayBack.add(id)
          file(id, true)
        }
        void engine.bringBack(done).then((still) => {
          for (const id of still) file(id, false)
          for (const id of done) onTheirWayBack.delete(id)
          const left = still.length
          if (left > 0)
            tellListFailure(
              `${chats(left)} could not be brought back, and ${left === 1 ? 'is' : 'are'} still archived everywhere.`,
            )
        })
      },
    })
  }, [engine, movable, file])

  return {
    count: filed.length,
    movable: movable.length,
    moving,
    shown: engine?.available === true && filed.length > 0 && !notNow,
    putAway: useCallback(() => {
      setNotNow(true)
      try {
        localStorage.setItem(NOT_NOW_KEY, '1')
      } catch {
        /* Private mode or a full store: put away for this visit. */
      }
    }, []),
    archiveEverywhere,
  }
}

/**
 * What the engine says is archived needs no entry in this browser any more.
 * Only when it is new there: an undo, in another tab too, files a chat here
 * before the engine has let go of it.
 */
export function useForgetArchivedElsewhere(
  engine: Pick<ArchivedConversations, 'chats'> | undefined,
  filedHere: ReadonlySet<string>,
  file: (id: string, archived: boolean) => void,
): void {
  const seen = useRef<ReadonlySet<string>>(new Set())
  useEffect(() => {
    const there = new Set<string>()
    for (const { id, sessionMetadata } of engine?.chats ?? []) {
      if (typeof sessionMetadata?.archived_at !== 'number') continue
      there.add(id)
      if (filedHere.has(id) && !seen.current.has(id) && !onTheirWayBack.has(id))
        file(id, false)
    }
    seen.current = there
  }, [engine?.chats, filedHere, file])
}
