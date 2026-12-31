import { useSyncExternalStore } from 'react'

/**
 * Which buttons stand in the message box. The choice is the person's and lives
 * in the engine's `configuration` (`hooks/use-message-bar.ts`); the copy here
 * is what the box is drawn with at the first paint, and offline.
 *
 * Only what the person changed is in it. A button that isn't is where it is by
 * default, so a better default later still reaches them.
 */
export type MessageBar = Readonly<Record<string, boolean>>

export const MESSAGE_BAR_ENTRY = 'console-message-bar'

export function isMessageBarConfiguration(entry: {
  id: string
  metadata?: unknown
}) {
  return (
    entry.id === MESSAGE_BAR_ENTRY &&
    entry.metadata !== null &&
    typeof entry.metadata === 'object' &&
    'iii_console' in entry.metadata &&
    entry.metadata.iii_console === 'message-bar'
  )
}

const EMPTY: MessageBar = Object.freeze({})
const MAX_BUTTONS = 100
/** The console's own ids, and those of workers' controls. */
const BUTTON_ID = /^[A-Za-z0-9][\w.:-]{0,99}$/

/** Anything but an object counts as nothing chosen, and so does a part of it
 *  that is no button's yes or no. */
export function parseMessageBar(value: unknown): MessageBar {
  if (value === null || typeof value !== 'object' || Array.isArray(value))
    return EMPTY
  return Object.fromEntries(
    Object.entries(value)
      .filter(
        (each): each is [string, boolean] =>
          typeof each[1] === 'boolean' && BUTTON_ID.test(each[0]),
      )
      .slice(0, MAX_BUTTONS),
  )
}

const COPY_KEY = 'iii-message-bar'
/** What was changed here and the engine doesn't have yet. */
const UNSAVED_KEY = 'iii-message-bar-unsaved'

function readStored(key: string): MessageBar {
  try {
    return parseMessageBar(JSON.parse(localStorage.getItem(key) ?? 'null'))
  } catch {
    return EMPTY
  }
}

function writeStored(key: string, bar: MessageBar) {
  try {
    if (Object.keys(bar).length > 0)
      localStorage.setItem(key, JSON.stringify(bar))
    else localStorage.removeItem(key)
  } catch {
    // Without storage it holds until the page is closed.
  }
}

const listeners = new Set<() => void>()
let shown: MessageBar | undefined
let unsaved: MessageBar | undefined

const read = () => {
  shown ??= readStored(COPY_KEY)
  return shown
}

export const unsavedMessageBar = (): MessageBar => {
  unsaved ??= readStored(UNSAVED_KEY)
  return unsaved
}

/** What is drawn from now on, and what of it the engine still has to take. */
export function rememberMessageBar(bar: MessageBar, open: MessageBar): void {
  shown = bar
  unsaved = open
  writeStored(COPY_KEY, bar)
  writeStored(UNSAVED_KEY, open)
  for (const listener of [...listeners]) listener()
}

export const rememberedMessageBar = read

function subscribe(listener: () => void): () => void {
  const onStorage = (event: StorageEvent) => {
    if (event.key !== COPY_KEY && event.key !== null) return
    shown = undefined
    unsaved = undefined
    listener()
  }
  listeners.add(listener)
  window.addEventListener('storage', onStorage)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('storage', onStorage)
  }
}

export const useMessageBar = (): MessageBar =>
  useSyncExternalStore(subscribe, read, () => EMPTY)

/** The console's own buttons. A worker's control is kept under its plain `id`,
 *  so one that is called `memory`, too, has a switch of its own. */
export const OWN_BUTTON = {
  agent: 'ade:agent',
  memory: 'ade:memory',
  mode: 'ade:mode',
  permissions: 'ade:permissions',
} as const

/** The console's stand-in for a control is the same button to the person. */
const SAME_BUTTON: Readonly<Record<string, string>> = {
  'ade:judge-setup': 'judge-provider',
}

export const barId = (id: string): string =>
  Object.hasOwn(SAME_BUTTON, id) ? SAME_BUTTON[id] : id

/** Every button stands in the box until the person takes it out. */
export const isInBar = (bar: MessageBar, id: string): boolean =>
  bar[barId(id)] !== false

/** The row of a started chat is there only for who asked for it. */
export const FOLDER_ROW = 'ade:folder-row'
export const keepsFolderRow = (bar: MessageBar): boolean =>
  bar[FOLDER_ROW] === true
