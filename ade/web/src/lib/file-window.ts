/**
 * The file shown in a window over the chat, when the person chose that over
 * the panel (`lib/file-link-target.ts`). Its context stays apart from
 * `lib/panel-context.ts`: every open IDE page listens to that one, so the IDE
 * beside the chat would open the file too.
 */

import { useSyncExternalStore } from 'react'
import type {
  JsonValue,
  PanelContextEvent,
  PanelOpenRequest,
} from '@/types/injectable-ui'

/** The chat a file link was clicked in. */
export interface FileLinkOrigin {
  chatId?: string
  workingDir: string | null
  /** The link; focus returns to it when the window closes. */
  opener: Element | null
}

export interface FileWindow extends FileLinkOrigin {
  /** Stands in for a pane's id; every window gets a new one. */
  paneId: string
  file: PanelContextEvent
  /** What the page last said it shows; null = it hasn't since the link. */
  shows: JsonValue | null
  /** Where the linked file is, once the page has said it: of `~/` only its
   *  worker knows. */
  linked: string | null
  /** The chat is no longer on screen: the window should close. */
  chatLeft: boolean
}

/** The paths in what a page is opened with, or says it shows. */
export function pathsOf(context: JsonValue): {
  path?: string
  homePath?: string
} {
  const { path, homePath } =
    context !== null && typeof context === 'object' && !Array.isArray(context)
      ? context
      : {}
  return {
    ...(typeof path === 'string' ? { path } : {}),
    ...(typeof homePath === 'string' ? { homePath } : {}),
  }
}

let nextEventId = 1
let current: FileWindow | null = null
const listeners = new Set<() => void>()

function set(next: FileWindow | null): void {
  current = next
  for (const listener of [...listeners]) listener()
}

/** Open the window, or show another file in the one that is open. */
export function openFileWindow(
  { pageId, context }: PanelOpenRequest,
  origin: FileLinkOrigin,
): void {
  set({
    ...origin,
    // A link inside the window goes with it; the first one is still there.
    opener: current?.opener ?? origin.opener,
    paneId: current?.paneId ?? `window:${crypto.randomUUID()}`,
    file: { id: nextEventId++, pageId, context: context ?? null },
    shows: null,
    linked: null,
    chatLeft: false,
  })
}

/** The page in the window says what it shows now. */
export function reportFileWindow(shows: JsonValue): void {
  if (current === null) return
  // The first one that can be it: the page opens the linked file first.
  const { homePath } = pathsOf(current.file.context)
  const { path } = pathsOf(shows)
  const linked =
    current.linked ??
    (homePath !== undefined && path?.endsWith(homePath.slice(1)) ? path : null)
  set({ ...current, shows, linked })
}

export function closeFileWindow(): void {
  if (current !== null) set(null)
}

/** The chat left the screen; the window asks about unsaved work, then goes. */
export function leaveFileWindowChat(chatId: string): void {
  if (current?.chatId === chatId) set({ ...current, chatLeft: true })
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export function useFileWindow(): FileWindow | null {
  return useSyncExternalStore(
    subscribe,
    () => current,
    () => null,
  )
}
