// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Conversation } from '@/types/chat'
import {
  FINISHED_UNSEEN_KEY,
  SCHEDULED_UNSEEN_PREFIX,
  useFinishedUnseen,
} from './finished-unseen'
import { chatListRow } from './quiet-run'

const id = 'daily'
const schedule = { cron_schedule: id }
const away = new Set<string>()
const quiet = { previous: 10, through: 30 }

function chat(
  status: 'working' | 'done',
  at: number,
  verdict?: typeof quiet,
): Conversation {
  return {
    id,
    title: 'Daily',
    model: null,
    messages: [],
    createdAt: 1,
    status,
    serverStatusUpdatedAt: at,
    updatedAt: at + 60_000, // This browser's clock is ahead.
    sessionMetadata: { ...schedule, cron_quiet: verdict },
  }
}

const roots: Root[] = []
function tab() {
  const host = document.createElement('div')
  const root = createRoot(host)
  roots.push(root)
  function Panel({ row, open }: { row: Conversation; open: boolean }) {
    const unread = useFinishedUnseen(
      [chatListRow(row)],
      open ? new Set([id]) : away,
    )
    return <div>{unread.has(id) ? 'unread' : 'read'}</div>
  }
  return {
    show(row: Conversation, open = false) {
      act(() => root.render(<Panel row={row} open={open} />))
    },
    state: () => host.textContent,
  }
}

function notify(key: string) {
  act(() => {
    window.dispatchEvent(new StorageEvent('storage', { key }))
  })
}

const key = (at: number, chatId = id) =>
  `${SCHEDULED_UNSEEN_PREFIX}${chatId}:${at}`
const stored = (at: number) => localStorage.getItem(key(at))

beforeEach(() => {
  localStorage.clear()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
})

afterEach(() => {
  for (const root of roots) act(() => root.unmount())
  roots.length = 0
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it('keeps a finding written between reading and removing a quiet mark', () => {
  const a = tab()
  const b = tab()
  for (const reader of [a, b]) {
    reader.show(chat('working', 20))
    reader.show(chat('done', 30))
  }
  expect(stored(30)).toBe('1')
  b.show(chat('working', 40))

  // B writes after A picked the key to remove, before the removal lands.
  const remove = localStorage.removeItem.bind(localStorage)
  const interleave = vi.spyOn(Storage.prototype, 'removeItem')
  interleave.mockImplementationOnce((name) => {
    expect(name).toBe(key(30))
    expect(stored(30)).toBe('1')
    localStorage.setItem(key(50), '1')
    remove(name)
  })
  a.show(chat('done', 30, quiet))
  expect(interleave).toHaveBeenCalledOnce()
  expect(stored(30)).toBeNull()
  expect(stored(50)).toBe('1')
  notify(key(50))
  notify(key(30))
  expect(a.state()).toBe('unread')
  expect(b.state()).toBe('unread')
  b.show(chat('done', 50), true)
  notify(key(50))
  expect(a.state()).toBe('read')
  expect(b.state()).toBe('read')
})

it('uses server time and removes only the covered interval', () => {
  const reader = tab()
  reader.show(chat('working', 20))
  reader.show(chat('done', 30))
  expect(stored(30)).toBe('1')
  const row = chat('done', 30, quiet)
  expect(chatListRow(row).updatedAt).toBe(10)
  reader.show(row)
  expect(stored(30)).toBeNull()
  expect(reader.state()).toBe('read')
  for (const at of [10, 20, 30, 50]) localStorage.setItem(key(at), '1')
  notify(key(20))
  expect([10, 20, 30, 50].map(stored)).toEqual(['1', null, null, '1'])
})

it('an older console and a scheduled check keep each other’s marks', () => {
  const reader = tab()
  reader.show(chat('working', 20))
  reader.show(chat('done', 30))
  expect(localStorage.getItem(FINISHED_UNSEEN_KEY)).toBeNull()
  localStorage.setItem(FINISHED_UNSEEN_KEY, JSON.stringify(['other', id]))
  notify(FINISHED_UNSEEN_KEY)
  expect(stored(30)).toBe('1')
  localStorage.removeItem(FINISHED_UNSEEN_KEY)
  notify(FINISHED_UNSEEN_KEY)
  expect(reader.state()).toBe('unread')
  expect(stored(30)).toBe('1')
  localStorage.setItem(FINISHED_UNSEEN_KEY, JSON.stringify(['other', id]))
  // Open before this tab receives either storage event.
  localStorage.setItem(key(50), '1')
  reader.show(chat('done', 30), true)
  expect(stored(30)).toBeNull()
  expect(stored(50)).toBeNull()
  expect(localStorage.getItem(FINISHED_UNSEEN_KEY)).toBe('["other"]')
})

it('a provisional finish cannot displace an older unread id', () => {
  const full = JSON.stringify(Array.from({ length: 200 }, (_, i) => String(i)))
  localStorage.setItem(FINISHED_UNSEEN_KEY, full)
  const reader = tab()
  reader.show(chat('working', 20))
  reader.show(chat('done', 30))
  expect(stored(30)).toBe('1')
  reader.show(chat('done', 30, quiet))
  expect(localStorage.getItem(FINISHED_UNSEEN_KEY)).toBe(full)
})

it('keeps the first and last finishes of a chat nobody opens', () => {
  localStorage.setItem(key(1, 'other'), '1')
  for (let at = 1; at <= 40; at++) localStorage.setItem(key(at), '1')
  const reader = tab()
  reader.show(chat('working', 41))
  reader.show(chat('done', 42))
  const kept = Array.from({ length: 42 }, (_, i) => i + 1).filter(stored)
  expect(kept).toHaveLength(20)
  expect(kept.slice(9, 11)).toEqual([10, 32])
  expect(stored(42)).toBe('1')
  // Its verdict takes back that one alone, after a reload too.
  const row = chat('done', 42, { previous: 40, through: 42 })
  reader.show(row)
  expect(stored(42)).toBeNull()
  expect(stored(40)).toBe('1')
  const reload = tab()
  reload.show(row)
  expect(reload.state()).toBe('unread')
  expect(localStorage.getItem(key(1, 'other'))).toBe('1')
  expect(localStorage.getItem(FINISHED_UNSEEN_KEY)).toBeNull()
})

it('keeps a finding in this tab when storage fills up', () => {
  const reader = tab()
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new DOMException('Storage full', 'QuotaExceededError')
  })
  reader.show(chat('working', 20))
  reader.show(chat('done', 30))
  notify('unrelated')
  reader.show(chat('working', 40))
  reader.show(chat('done', 50, { previous: 30, through: 50 }))
  expect(reader.state()).toBe('unread')
  reader.show(chat('done', 50), true)
  expect(reader.state()).toBe('read')
})

it('takes a chat made for one run like the lasting one', () => {
  const oneRun = (at: number, verdict?: typeof quiet): Conversation => ({
    ...chat('done', at, verdict),
    sessionMetadata: { cron_schedule_run: 'daily', cron_quiet: verdict },
  })
  const device = tab()
  device.show(chat('working', 20))
  device.show(oneRun(30))
  expect(device.state()).toBe('unread')
  device.show(oneRun(30, quiet))
  expect(device.state()).toBe('read')
  expect(chatListRow(oneRun(30, quiet)).updatedAt).toBe(10)
})
