import { useDiffPrefs } from '@iii-workers/editor-prefs'
import { useEffect, useRef } from 'react'
import { getIiiClient, type IiiClient } from '@/lib/iii-client'
import { requestPanelOpen } from '@/lib/panel-context'
import {
  changedAtLeast,
  type FolderState,
  readFolder,
} from '@/lib/turn-changes'

/**
 * Opens the changes beside a chat when its turn finishes, for who asked for
 * it (Settings, Diffs). What counts as a change worth looking at, and that a
 * panel the person opened or closed since the turn began wins, comes from
 * T3 Code (`ade/NOTICE`).
 */

const WORTH_IT = { files: 3, lines: 50 }
/** Files can land a moment after the turn: a sub-agent's, a build's. */
const LOOKS_AFTER_MS = [300, 1500, 4000]

const call: IiiClient['call'] = async (...args) =>
  (await getIiiClient()).call(...args)

interface Watch {
  cwd: string
  /** The folder when the turn began. */
  before: Promise<FolderState | null>
  /** What was beside the chat then. */
  panels: string | undefined
  /** Somebody opened or closed something since. */
  touched: boolean
}

/** Outside the component: a turn goes on while its chat is off screen. */
const watches = new Map<string, Watch>()
const panelsBeside = new Map<string, string>()

/** The workspace says what is beside a chat on screen, each time it changes. */
export function notePanelsBeside(chatId: string, panels: string): void {
  panelsBeside.set(chatId, panels)
  const watch = watches.get(chatId)
  if (watch && watch.panels !== panels) watch.touched = true
}

/** Whether a chat is on screen with nothing beside it, and room for it. */
let standsAlone: (chatId: string) => boolean = () => false

export function setStandsAlone(check: (chatId: string) => boolean): void {
  standsAlone = check
}

/** Chats a column shows: that one says itself how a turn ended. */
const onScreen = new Set<string>()

/** Turns that ended off screen: nothing waits to jump open later. */
export function forgetTurnsExcept(working: ReadonlySet<string>): void {
  for (const id of watches.keys())
    if (!onScreen.has(id) && !working.has(id)) watches.delete(id)
}

function watchFolder(chatId: string, cwd: string): void {
  const watch = watches.get(chatId)
  // One queued message after the other: what the first changed still counts.
  if (watch?.cwd === cwd) return
  // Beside something else nothing opens, not after it was closed either.
  if (!watch && !standsAlone(chatId)) return
  watches.set(chatId, {
    cwd,
    before: readFolder(call, cwd).catch(() => null),
    panels: watch ? watch.panels : panelsBeside.get(chatId),
    // It moved to another folder: what the person did still stands.
    touched: watch?.touched ?? false,
  })
}

async function openWhenWorthIt(
  chatId: string,
  watch: Watch,
  isOver: () => boolean,
): Promise<void> {
  const wanted = () =>
    !isOver() &&
    !watch.touched &&
    standsAlone(chatId) &&
    // Another window of the same workspace does it, or nobody is looking.
    document.visibilityState === 'visible'
  const before = await watch.before
  let waited = 0
  for (const at of before ? LOOKS_AFTER_MS : []) {
    await new Promise((resolve) => setTimeout(resolve, at - waited))
    waited = at
    if (!wanted()) return
    if (!(before && (await changedAtLeast(call, before, WORTH_IT)))) continue
    if (!wanted()) return
    // First: that this opens is not the person's doing.
    watches.delete(chatId)
    requestPanelOpen(
      {
        pageId: 'ide',
        context: { type: 'source-control', cwd: watch.cwd },
        conversationId: chatId,
      },
      { quiet: true },
    )
    return
  }
}

export function useChangesAfterTurn({
  chatId,
  cwd,
  running,
  completed,
  sideChatOpen,
  off,
}: {
  chatId: string
  cwd: string | null
  running: boolean
  /** The last turn ran to its end: no Stop, no failure, no open question. */
  completed: boolean
  /** The chat's own pane shows a side chat: that is something beside it. */
  sideChatOpen: boolean
  /** For a side chat itself. */
  off: boolean
}): void {
  const [{ openChangesAfterTurn }] = useDiffPrefs()
  const enabled = openChangesAfterTurn && !off
  // What this chat column saw last, to tell a turn's start and end from a
  // chat that was already running, or done, when it came on screen.
  const seen = useRef<{
    chatId: string
    running: boolean
    /** It saw the running turn begin. */
    began: boolean
  }>(null)

  useEffect(() => {
    if (off) return
    onScreen.add(chatId)
    return () => {
      onScreen.delete(chatId)
    }
  }, [chatId, off])

  useEffect(() => {
    const last = seen.current?.chatId === chatId ? seen.current : null
    const began =
      running && !!last && (last.running ? last.began : !last.running)
    seen.current = { chatId, running, began }
    if (!enabled) {
      if (!off) watches.delete(chatId)
      return
    }
    const watch = watches.get(chatId)
    if (running) {
      if (cwd && (began || watch)) watchFolder(chatId, cwd)
      return
    }
    if (!watch) return
    // It ended while another chat was on screen, or not by itself.
    if (!last || !completed || sideChatOpen) {
      watches.delete(chatId)
      return
    }
    let over = false
    openWhenWorthIt(chatId, watch, () => over)
      // Nobody clicked anything, so nobody waits for an error.
      .catch(() => {})
      .finally(() => {
        // The next turn of the queue goes on with this watch.
        if (!over && watches.get(chatId) === watch) watches.delete(chatId)
      })
    return () => {
      over = true
    }
  }, [chatId, cwd, enabled, off, running, completed, sideChatOpen])
}
