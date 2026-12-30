// @vitest-environment jsdom
import { act, StrictMode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Message } from '@/types/chat'
import { saveReadingPlace } from './reading-place'
import { useLoadReadingPlace } from './use-load-reading-place'

const message = (id: string, extra: object = {}) =>
  ({ id, role: 'user', content: id, createdAt: 1, ...extra }) as Message

let root: Root
let loaded: () => void
let waiting: boolean[]
const loadBackTo = vi.fn(
  () =>
    new Promise<void>((resolve) => {
      loaded = resolve
    }),
)

function Chat(props: Partial<Parameters<typeof useLoadReadingPlace>[0]>) {
  waiting.push(
    useLoadReadingPlace({
      chat: 'c',
      messages: [message('e_9')],
      hydrated: true,
      hasMore: true,
      outranked: false,
      loadBackTo,
      ...props,
    }),
  )
  return null
}
const draw = (props: Parameters<typeof Chat>[0] = {}) =>
  act(async () =>
    root.render(
      <StrictMode>
        <Chat {...props} />
      </StrictMode>,
    ),
  )

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  sessionStorage.clear()
  loadBackTo.mockClear()
  waiting = []
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.useRealTimers()
})

const left = (entry: string) =>
  saveReadingPlace('c', { entry, at: 1, offset: 10 })

it('loads back to the entry of the place, once, and waits for it', async () => {
  left('e_2:1')
  await draw()
  expect(waiting.at(-1)).toBe(true)
  expect(loadBackTo.mock.calls).toEqual([['e_2']])
  await draw({ messages: [message('e_2:1'), message('e_9')] })
  await act(async () => loaded())
  expect(waiting.at(-1)).toBe(false)
  expect(loadBackTo).toHaveBeenCalledTimes(1)
})

it.each([
  ['nothing was saved', undefined, {}],
  ['the place is loaded', 'e_9', {}],
  ['the place is the notice of a list that is loaded', 'e_9:checklist', {}],
  ['there is nothing older', 'e_2', { hasMore: false }],
  ['something else says where to open', 'e_2', { outranked: true }],
  [
    'a call waits for the person',
    'e_2',
    {
      messages: [
        message('e_9', { role: 'function-call', pendingApproval: true }),
      ],
    },
  ],
])('does not wait when %s', async (_, entry, props) => {
  if (entry) left(entry)
  await draw(props)
  expect(waiting).not.toContain(true)
  // Nor later, when the chat has long been open.
  await draw()
  expect(waiting).not.toContain(true)
  expect(loadBackTo).not.toHaveBeenCalled()
})

it('shows the chat after three seconds without an answer', async () => {
  left('e_2')
  await draw()
  await act(async () => vi.advanceTimersByTime(2900))
  expect(waiting.at(-1)).toBe(true)
  await act(async () => vi.advanceTimersByTime(200))
  expect(waiting.at(-1)).toBe(false)
})

it('waits for the first page before it decides', async () => {
  left('e_2')
  await draw({ hydrated: false, messages: [] })
  expect(loadBackTo).not.toHaveBeenCalled()
  await draw()
  expect(loadBackTo).toHaveBeenCalledTimes(1)
})
