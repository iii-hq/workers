import { useEffect, useRef } from 'react'
import {
  formatBinding,
  type Platform,
  shortcutPlatform,
} from '@/lib/keybindings/bindings'
import { getPageCommands } from '@/lib/page-commands'
import type { PageCommandsApi } from '@/types/injectable-ui'

/**
 * T3 Code has Mod+Shift+S and Mod+Shift+P. Firefox takes a screenshot and opens
 * a private window with them, so these are on the tier of the go-to keys.
 */
export const ARCHIVE_KEY = { mac: ['Ctrl+Cmd+S'], other: ['Alt+Shift+S'] }
export const PIN_KEY = { mac: ['Ctrl+Cmd+P'], other: ['Alt+Shift+P'] }

/** As a menu prints it: ⌃⌘P, or alt+shift+P. The key the command has, which
 *  can be another one than its default, or none. */
export function keyLabel(
  command: 'archive' | 'pin',
  platform: Platform = shortcutPlatform(),
): string | undefined {
  const registered = getPageCommands().find(
    (entry) => entry.key === `chat.${command}` && entry.paneId !== undefined,
  )
  const key = command === 'pin' ? PIN_KEY : ARCHIVE_KEY
  const binding = (registered?.bindings ?? key[platform])[0]
  return (
    binding &&
    formatBinding(binding, platform).join(platform === 'mac' ? '' : '+')
  )
}

/** Archive and pin for the open chat: in the palette, and by key while the
 *  chat pane has the keyboard. */
export function useListCommands({
  commands,
  chat,
  toggleArchive,
  togglePin,
}: {
  commands: PageCommandsApi | undefined
  /** The open chat, when it is a main chat of the list or the archive. */
  chat: {
    id: string
    archived: boolean
    pinned: boolean
    canPin: boolean
  } | null
  toggleArchive: (id: string) => void
  togglePin: (id: string) => void
}): void {
  const latest = useRef({ chat, toggleArchive, togglePin })
  useEffect(() => {
    latest.current = { chat, toggleArchive, togglePin }
  })
  useEffect(() => {
    if (!commands) return
    const is = (archived: boolean, pinned?: boolean) => () => {
      const { chat } = latest.current
      return (
        chat !== null &&
        chat.archived === archived &&
        (pinned === undefined || (chat.canPin && chat.pinned === pinned))
      )
    }
    const run = (what: 'toggleArchive' | 'togglePin') => () => {
      const { chat } = latest.current
      if (chat) latest.current[what](chat.id)
    }
    return commands.register([
      {
        id: 'archive',
        title: 'Archive chat',
        detail: 'Put this chat away and go on to the next',
        keywords: ['done', 'hide', 'file', 'close'],
        shortcut: ARCHIVE_KEY,
        firesWhileTyping: true,
        enabled: is(false),
        run: run('toggleArchive'),
      },
      {
        id: 'unarchive',
        title: 'Unarchive chat',
        detail: 'Bring this chat back to the list',
        keywords: ['restore', 'archive'],
        shortcut: ARCHIVE_KEY,
        firesWhileTyping: true,
        enabled: is(true),
        run: run('toggleArchive'),
      },
      {
        id: 'pin',
        title: 'Pin chat',
        detail: 'Keep this chat at the top of the list',
        keywords: ['top', 'keep', 'favorite'],
        shortcut: PIN_KEY,
        firesWhileTyping: true,
        enabled: is(false, false),
        run: run('togglePin'),
      },
      {
        id: 'unpin',
        title: 'Unpin chat',
        detail: 'Let this chat go from the top of the list',
        keywords: ['pin'],
        shortcut: PIN_KEY,
        firesWhileTyping: true,
        enabled: is(false, true),
        run: run('togglePin'),
      },
    ])
  }, [commands])
}
