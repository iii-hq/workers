// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { SEEN_WAKES_KEY, useWokenChats } from './seen-wakes'

const START = 1_000
let root: Root
let woken: string[]

function List({ until, open, now, readAt }: Parameters<typeof render>[0]) {
  const chats = [{ id: 'a', snoozed: { at: 1, until } }, { id: 'plain' }]
  const visible = new Set(open ? ['a'] : [])
  woken = [...useWokenChats(chats, visible, now, () => readAt)]
  return null
}
const render = (props: {
  until?: number
  open?: boolean
  now: number
  readAt?: number
}) => act(async () => root.render(<List {...props} />))

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  vi.setSystemTime(START)
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  localStorage.clear()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('says that a chat woke until it was opened, also after a reload', async () => {
  await render({ until: 2_000, now: 1_500 })
  expect(woken).toEqual([])
  await render({ until: 2_000, now: 2_000 })
  expect(woken).toEqual(['a'])
  await act(async () => root.unmount())
  vi.setSystemTime(3_000)
  root = createRoot(document.createElement('div'))
  await render({ until: 2_000, now: 3_000 })
  expect(woken).toEqual(['a'])
  await render({ until: 2_000, now: 3_000, open: true })
  await render({ until: 2_000, now: 3_000 })
  expect(woken).toEqual([])
  // Snoozed again, and awake again: that is news.
  await render({ until: 4_000, now: 4_000 })
  expect(woken).toEqual(['a'])
})

it('counts one that woke on the screen as seen', async () => {
  await render({ until: 2_000, now: 1_500, open: true })
  await render({ until: 2_000, now: 2_000, open: true })
  await render({ until: 2_000, now: 2_000 })
  expect(woken).toEqual([])
})

it('is seen once the chat was opened on another device', async () => {
  await render({ until: 2_000, now: 2_000, readAt: 1_999 })
  expect(woken).toEqual(['a'])
  await render({ until: 2_000, now: 2_000, readAt: 2_000 })
  expect(woken).toEqual([])
})

it('makes no news of what woke before this browser kept it', async () => {
  await render({ until: 500, now: START })
  expect(woken).toEqual([])
  expect(localStorage.getItem(SEEN_WAKES_KEY)).toContain('"since":1000')
})

it('says nothing of a chat without a time, and keeps nothing without snoozes', async () => {
  await render({ now: 5_000 })
  expect(woken).toEqual([])
  localStorage.clear()
  const Plain = () => {
    useWokenChats([{ id: 'plain' }], new Set(), 1, () => undefined)
    return null
  }
  await act(async () => root.render(<Plain />))
  expect(localStorage.getItem(SEEN_WAKES_KEY)).toBeNull()
})
