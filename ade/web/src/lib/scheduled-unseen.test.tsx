// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Conversation } from '@/types/chat'
import {
  FINISHED_UNSEEN_KEY,
  SCHEDULED_UNSEEN_KEY,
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

function notify(key: string, oldValue: string | null = null) {
  const newValue = localStorage.getItem(key)
  act(() => {
    window.dispatchEvent(
      new StorageEvent('storage', { key, oldValue, newValue }),
    )
  })
}

const stored = () => localStorage.getItem(SCHEDULED_UNSEEN_KEY)
const dates = (...times: number[]) => JSON.stringify({ [id]: times })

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

it('a late verdict in one tab keeps the other tab’s newer finding', () => {
  const a = tab()
  const b = tab()
  for (const reader of [a, b]) {
    reader.show(chat('working', 20))
    reader.show(chat('done', 30))
  }
  expect(stored()).toBe(dates(30))
  b.show(chat('working', 40))
  b.show(chat('done', 50))
  expect(stored()).toBe(dates(30, 50))
  // A has not received B's storage event yet.
  a.show(chat('done', 30, quiet))
  expect(stored()).toBe(dates(50))
  notify(SCHEDULED_UNSEEN_KEY, dates(30, 50))
  expect(a.state()).toBe('unread')
  expect(b.state()).toBe('unread')
  expect(stored()).toBe(dates(50))
  b.show(chat('done', 50), true)
  notify(SCHEDULED_UNSEEN_KEY, dates(50))
  expect(a.state()).toBe('read')
  expect(b.state()).toBe('read')
})

it('uses server time and removes only the covered interval', () => {
  const reader = tab()
  reader.show(chat('working', 20))
  reader.show(chat('done', 30))
  expect(stored()).toBe(dates(30))
  const row = chat('done', 30, quiet)
  expect(chatListRow(row).updatedAt).toBe(10)
  reader.show(row)
  expect(stored()).toBeNull()
  expect(reader.state()).toBe('read')
  localStorage.setItem(SCHEDULED_UNSEEN_KEY, dates(10, 20, 30, 50))
  notify(SCHEDULED_UNSEEN_KEY)
  expect(stored()).toBe(dates(10, 50))
})

it('an older console and a scheduled check keep each other’s marks', () => {
  const reader = tab()
  reader.show(chat('working', 20))
  reader.show(chat('done', 30))
  expect(localStorage.getItem(FINISHED_UNSEEN_KEY)).toBeNull()
  localStorage.setItem(FINISHED_UNSEEN_KEY, JSON.stringify(['other', id]))
  notify(FINISHED_UNSEEN_KEY)
  expect(stored()).toBe(dates(30))
  localStorage.removeItem(FINISHED_UNSEEN_KEY)
  notify(FINISHED_UNSEEN_KEY)
  expect(reader.state()).toBe('unread')
  expect(stored()).toBe(dates(30))
  localStorage.setItem(FINISHED_UNSEEN_KEY, JSON.stringify(['other', id]))
  reader.show(chat('done', 30), true)
  expect(stored()).toBeNull()
  expect(localStorage.getItem(FINISHED_UNSEEN_KEY)).toBe('["other"]')
})

it('a provisional finish cannot displace an older unread id', () => {
  const full = JSON.stringify(Array.from({ length: 200 }, (_, i) => String(i)))
  localStorage.setItem(FINISHED_UNSEEN_KEY, full)
  const reader = tab()
  reader.show(chat('working', 20))
  reader.show(chat('done', 30))
  expect(stored()).toBe(dates(30))
  reader.show(chat('done', 30, quiet))
  expect(localStorage.getItem(FINISHED_UNSEEN_KEY)).toBe(full)
})

it('merges an older tab’s write without losing a newer local finish', () => {
  const reader = tab()
  reader.show(chat('working', 40))
  reader.show(chat('done', 50))
  localStorage.setItem(SCHEDULED_UNSEEN_KEY, dates(30))
  notify(SCHEDULED_UNSEEN_KEY)
  expect(stored()).toBe(dates(30, 50))
  reader.show(chat('done', 50, quiet))
  expect(stored()).toBe(dates(50))
  expect(reader.state()).toBe('unread')
})

it('keeps other chats unread when the scheduled list is full', () => {
  const full = Object.fromEntries(
    Array.from({ length: 200 }, (_, i) => [String(i), [10]]),
  )
  localStorage.setItem(SCHEDULED_UNSEEN_KEY, JSON.stringify(full))
  const reader = tab()
  reader.show(chat('working', 20))
  reader.show(chat('done', 30))
  expect(stored()).toBe(JSON.stringify(full))
  expect(reader.state()).toBe('unread')
  reader.show(chat('done', 30), true)
  expect(reader.state()).toBe('read')
})

it('keeps a finding in this tab when storage fills up', () => {
  const reader = tab()
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new DOMException('Storage full', 'QuotaExceededError')
  })
  reader.show(chat('working', 20))
  reader.show(chat('done', 30))
  reader.show(chat('working', 40))
  reader.show(chat('done', 50, { previous: 30, through: 50 }))
  expect(reader.state()).toBe('unread')
  reader.show(chat('done', 50), true)
  expect(reader.state()).toBe('read')
})
