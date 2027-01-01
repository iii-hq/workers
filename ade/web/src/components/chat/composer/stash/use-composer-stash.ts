// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { type RefObject, useCallback, useEffect, useRef, useState } from 'react'
import { errText } from '@/lib/errors'
import { matchesKeybinding } from '@/lib/keybindings/registry'
import {
  putBackStashed,
  refreshStash,
  type StashedPrompt,
  type StashRow,
  settleStashed,
  settleStashedIn,
  takeStashed,
  usePromptStash,
} from '@/lib/prompt-stash'
import { composerFor, onLastKeyDown } from '@/lib/type-to-compose'

/** What the stash needs of the draft (`use-draft-state`). */
interface StashedDraft {
  hasContent: boolean
  blocked: boolean
  /** Put the draft aside; it is in the stash or still here. */
  stash: () => Promise<void>
  /** Add a prompt below the draft; false when there is no editor any more. */
  unstash: (entry: StashedPrompt) => Promise<boolean>
  say: (notice: string) => void
}

export interface ComposerStash {
  rows: readonly StashRow[]
  /** Why this browser keeps none. */
  refused?: string
  open: boolean
  /** The row that the keys act on. */
  active: StashRow | undefined
  pick: (id: string) => void
  /** Those deleted here, until the list closes. */
  deleted: readonly StashedPrompt[]
  /** The shortcut: put the draft aside, or get one back. */
  press: () => void
  toggle: () => void
  close: () => void
  restore: (id: string) => void
  remove: (id: string) => void
  undoRemove: () => void
}

const GONE = 'It was already restored or deleted in another tab.'

export function useComposerStash(
  shellRef: RefObject<HTMLElement | null>,
  chat: { composerId: string; sessionId?: string },
  draft: StashedDraft,
): ComposerStash {
  const list = usePromptStash()
  const { rows } = list
  const { composerId, sessionId = composerId } = chat
  const rowsRef = useRef(rows)
  rowsRef.current = rows
  const [open, setOpen] = useState(false)
  const [picked, setPicked] = useState<string | null>(null)
  const [deleted, setDeleted] = useState<readonly StashedPrompt[]>([])
  const draftRef = useRef(draft)
  draftRef.current = draft
  // One at a time: a second press must not take a second prompt.
  const busy = useRef(false)
  const once = useCallback(async (work: () => Promise<void>) => {
    if (busy.current) return
    busy.current = true
    try {
      await work()
    } catch (err) {
      draftRef.current.say(`The stash could not be used: ${errText(err)}`)
    } finally {
      busy.current = false
    }
  }, [])

  const close = useCallback(() => {
    setOpen(false)
    setDeleted([])
  }, [])

  const { hasContent } = draft
  useEffect(() => {
    if (!hasContent) settleStashedIn(sessionId)
  }, [hasContent, sessionId])
  const restore = useCallback(
    (id: string) =>
      void once(async () => {
        const entry = await takeStashed(id)
        close()
        if (!entry) return draftRef.current.say(GONE)
        const back = await draftRef.current.unstash(entry).catch(() => false)
        // The chat was closed meanwhile.
        if (!back) await putBackStashed(entry)
      }),
    [once, close],
  )
  const remove = useCallback(
    (id: string) =>
      void once(async () => {
        // The next one is picked then, so that a second press goes on there.
        const at = rowsRef.current.findIndex((row) => row.id === id)
        const next = rowsRef.current[at + 1] ?? rowsRef.current[at - 1]
        const entry = await takeStashed(id)
        setPicked(next?.id ?? null)
        if (!entry) return
        // Gone at once, also when the page closes now: Undo has it from here.
        await settleStashed(id)
        setDeleted((before) => [...before, entry])
      }),
    [once],
  )
  const undoRemove = () =>
    void once(async () => {
      const last = deleted.at(-1)
      if (!last) return
      await putBackStashed(last)
      setDeleted(deleted.slice(0, -1))
    })

  const show = () => {
    refreshStash()
    setPicked(null)
    setOpen(true)
  }
  const press = () => {
    if (open) return close()
    if (draft.blocked) return
    if (draft.hasContent) return void once(draft.stash)
    if (rows.length === 1 && rows[0].readable) return restore(rows[0].id)
    show()
  }
  const openRef = useRef(open)
  openRef.current = open
  const pressRef = useRef(press)
  pressRef.current = press
  useEffect(
    () =>
      onLastKeyDown((event) => {
        if (event.defaultPrevented) return
        if (!matchesKeybinding('composer.stash', event)) return
        // Pages have a Save of their own: only from this composer or its list,
        // or from nowhere in its pane.
        const { target } = event
        const mine =
          target instanceof Element &&
          (shellRef.current?.contains(target) ||
            (openRef.current && target.closest('[data-stash-list]') !== null))
        if (!mine && composerFor(event)?.id !== composerId) return
        event.preventDefault()
        if (!event.repeat) pressRef.current()
      }),
    [shellRef, composerId],
  )

  return {
    rows,
    ...(list.state === 'refused' ? { refused: list.reason } : {}),
    open,
    deleted,
    press,
    // None in an empty stash.
    active: rows.find((row) => row.id === picked) ?? rows[0],
    pick: setPicked,
    toggle: () => (open ? close() : show()),
    close,
    restore,
    remove,
    undoRemove,
  }
}
