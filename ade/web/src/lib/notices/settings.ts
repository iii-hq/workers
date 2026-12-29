/**
 * What this browser does with a notice. The names of the choices, their labels
 * and the two questions about them are from T3 Code
 * (apps/web/src/threadNotifications.ts at 72387102edd). Copyright (c) 2026 T3
 * Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the sound half is the completion bell's own switch, so
 * whoever changes nothing keeps the sound they had, and an engine without
 * notices reads the same switch.
 */

import { useSyncExternalStore } from 'react'
import {
  loadCompletionBellEnabled,
  saveCompletionBellEnabled,
  subscribeCompletionBellPreference,
} from '@/lib/completion-bell'

export const NOTIFICATION_MODE_LABELS = {
  off: 'Off',
  sound: 'Sound only',
  notifications: 'Notifications only',
  'notifications-and-sound': 'Notifications with sound',
}
export type NotificationMode = keyof typeof NOTIFICATION_MODE_LABELS

export function hasNotificationSound(mode: NotificationMode) {
  return mode === 'sound' || mode === 'notifications-and-sound'
}

export function hasDesktopNotifications(mode: NotificationMode) {
  return mode === 'notifications' || mode === 'notifications-and-sound'
}

export interface NoticeSettings {
  mode: NotificationMode
  onlyNeedsYou: boolean
  showNames: boolean
  /** Words an agent or a program wrote, in a notice of the system. */
  showWords: boolean
}

const DEVICE_KEY = 'iii-notices-device'
const SYSTEM_KEY = 'iii-notices-system'
const ONLY_NEEDS_YOU_KEY = 'iii-notices-only-needs-you'
const NAMES_KEY = 'iii-notices-names'
const WORDS_KEY = 'iii-notices-words'
const KEYS = new Set([SYSTEM_KEY, ONLY_NEEDS_YOU_KEY, NAMES_KEY, WORDS_KEY])

/** Where the browser blocks storage, a choice lasts until a reload. */
const unstored = new Map<string, string>()

function read(key: string): string | null {
  try {
    return localStorage.getItem(key) ?? unstored.get(key) ?? null
  } catch {
    return unstored.get(key) ?? null
  }
}

function write(key: string, value: string): void {
  try {
    localStorage.setItem(key, value)
    unstored.delete(key)
  } catch {
    unstored.set(key, value)
  }
}

let device: string | undefined

/** This browser, the same in all its windows. */
export function noticeDeviceId(): string {
  if (device) return device
  device =
    read(DEVICE_KEY) ??
    `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`
  write(DEVICE_KEY, device)
  return device
}

function modeOf(system: boolean, sound: boolean): NotificationMode {
  if (system) return sound ? 'notifications-and-sound' : 'notifications'
  return sound ? 'sound' : 'off'
}

let current: NoticeSettings | undefined

/** The same object until one of them changes. */
export function getNoticeSettings(): NoticeSettings {
  const next: NoticeSettings = {
    mode: modeOf(read(SYSTEM_KEY) === 'true', loadCompletionBellEnabled()),
    onlyNeedsYou: read(ONLY_NEEDS_YOU_KEY) === 'true',
    showNames: read(NAMES_KEY) === 'true',
    showWords: read(WORDS_KEY) === 'true',
  }
  if (
    current?.mode !== next.mode ||
    current.onlyNeedsYou !== next.onlyNeedsYou ||
    current.showNames !== next.showNames ||
    current.showWords !== next.showWords
  )
    current = next
  return current
}

const listeners = new Set<() => void>()

export function updateNoticeSettings(patch: Partial<NoticeSettings>): void {
  const { mode, onlyNeedsYou, showNames, showWords } = patch
  if (onlyNeedsYou !== undefined)
    write(ONLY_NEEDS_YOU_KEY, String(onlyNeedsYou))
  if (showNames !== undefined) write(NAMES_KEY, String(showNames))
  if (showWords !== undefined) write(WORDS_KEY, String(showWords))
  if (mode !== undefined) {
    const system = hasDesktopNotifications(mode)
    // Two keys, and another window may read between them: what is turned on
    // goes first, or it would read "Off" there.
    if (system) write(SYSTEM_KEY, 'true')
    saveCompletionBellEnabled(hasNotificationSound(mode))
    if (!system) write(SYSTEM_KEY, 'false')
  }
  for (const listener of listeners) listener()
}

export function subscribeNoticeSettings(listener: () => void): () => void {
  // Another window of this browser changed one.
  const onStorage = (event: StorageEvent) => {
    if (event.key !== null && KEYS.has(event.key)) listener()
  }
  listeners.add(listener)
  window.addEventListener('storage', onStorage)
  const offBell = subscribeCompletionBellPreference(listener)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('storage', onStorage)
    offBell()
  }
}

export function useNoticeSettings(): NoticeSettings {
  return useSyncExternalStore(
    subscribeNoticeSettings,
    getNoticeSettings,
    getNoticeSettings,
  )
}

/** Tests: a browser that has never been here. */
export function resetNoticeSettingsForTests(): void {
  device = undefined
  current = undefined
  unstored.clear()
}
