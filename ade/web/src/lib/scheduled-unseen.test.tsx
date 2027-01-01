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
const schedule = { source: 'reports' }
const away = new Set<string>()
const quiet = { previous: 10, through: 30 }

function chat(
  status: 'working' | 'done' | 'error',
  at: number,
  verdict?: typeof quiet,
): Conversation {
  return {
    id,
    title: 'Daily',
    kind: 'automation',
    model: null,
    messages: [],
    createdAt: 1,
    status,
    serverStatusUpdatedAt: at,
    updatedAt: at + 60_000, // This browser's clock is ahead.
    sessionMetadata: { ...schedule, quiet_turn: verdict },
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

it('uses server time and removes only the exact finish', () => {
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
  expect([10, 20, 30, 50].map(stored)).toEqual(['1', '1', null, '1'])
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
    sessionMetadata: { quiet_turn: verdict },
  })
  const device = tab()
  device.show(chat('working', 20))
  device.show(oneRun(30))
  expect(device.state()).toBe('unread')
  device.show(oneRun(30, quiet))
  expect(device.state()).toBe('read')
  expect(chatListRow(oneRun(30, quiet)).updatedAt).toBe(10)
})

it('stays unread over quiet runs after a failure', () => {
  const reader = tab()
  reader.show(chat('error', 20))
  reader.show(chat('working', 25))
  // Cron leaves the first quiet finish after a failure without a mark.
  reader.show(chat('done', 30))
  reader.show(chat('working', 35))
  const later = chat('done', 40, { previous: 30, through: 40 })
  reader.show(later)
  expect(reader.state()).toBe('unread')
  expect(stored(30)).toBe('1')
  expect(stored(40)).toBeNull()
  expect(chatListRow(later).updatedAt).toBe(30)
})

it('dates a finish even before the chat metadata arrives', () => {
  const reader = tab()
  reader.show(chat('working', 20))
  reader.show({
    ...chat('done', 30),
    kind: undefined,
    sessionMetadata: undefined,
  })
  expect(stored(30)).toBe('1')
  reader.show(chat('done', 30, quiet))
  expect(reader.state()).toBe('read')
})

it('takes the mark while the clock of this browser is behind', () => {
  const through = Date.now() + 60_000
  const reader = tab()
  const row = chat('done', through, { ...quiet, through })
  reader.show(row)
  expect(reader.state()).toBe('read')
  expect(chatListRow(row).updatedAt).toBe(quiet.previous)
})

it('keeps the place and unread finish when a mark cannot apply', () => {
  const reader = tab()
  const row = chat('done', 30, quiet)
  const call = {
    id: 'c',
    role: 'function-call' as const,
    createdAt: 25,
    functionId: 'reports::send',
    input: {},
  }
  const cases: Record<string, Partial<Conversation>> = {
    failed: { status: 'error' },
    stopped: { statusReason: 'stopped' },
    question: {
      statusReason: 'awaiting answer',
      sessionMetadata: { quiet_turn: { ...quiet, awaiting_answer: false } },
    },
    card: {
      messages: [
        {
          ...call,
          functionId: 'harness::ask',
          output: { status: 'awaiting_answer' },
        },
      ],
    },
    approval: { messages: [{ ...call, pendingApproval: true }] },
    working: { status: 'working' },
    person: {
      messages: [{ role: 'user', id: 'u', createdAt: 31, content: 'Wait' }],
    },
    later: { serverActivityAt: 31 },
    earlier: { createdAt: 11 },
    reversed: {
      sessionMetadata: { quiet_turn: { previous: 31, through: 30 } },
    },
    empty: { sessionMetadata: { quiet_turn: { previous: 30, through: 30 } } },
    stale: { serverStatusUpdatedAt: 31 },
    pending: {
      sessionMetadata: { quiet_turn: { ...quiet, awaiting_answer: true } },
    },
    invalid: {
      sessionMetadata: { quiet_turn: { ...quiet, awaiting_answer: 'no' } },
    },
  }
  for (const [name, patch] of Object.entries(cases)) {
    const changed = { ...row, ...patch }
    const at = changed.serverStatusUpdatedAt ?? 30
    localStorage.setItem(key(at), '1')
    reader.show(changed)
    notify(key(at))
    const shown = chatListRow(changed)
    expect(shown.updatedAt, name).toBe(row.updatedAt)
    expect(shown.status, name).toBe(changed.status)
    if (name !== 'pending')
      expect(shown.statusReason, name).toBe(changed.statusReason)
    expect(stored(at), name).toBe('1')
  }
})
