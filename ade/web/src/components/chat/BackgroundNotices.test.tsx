// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { emptyConversation } from '@/hooks/use-conversations'
import {
  dismissBackgroundNotice,
  noticeBackgroundStart,
} from '@/lib/background-notices'
import { BackgroundNotices } from './BackgroundNotices'

let root: Root
const onOpen = vi.fn()
const chat = { ...emptyConversation('a::one', 'high'), title: 'Fix it' }

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  dismissBackgroundNotice(chat.id)
})

const render = () =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <BackgroundNotices onOpen={onOpen} />
      </TooltipProvider>,
    ),
  )
const words = () => document.body.textContent
const press = (name: string) =>
  act(async () =>
    [...document.querySelectorAll('button')]
      .find((b) => (b.getAttribute('aria-label') ?? b.textContent) === name)
      ?.click(),
  )

it('says that a chat started, and opens it', async () => {
  await render()
  await act(async () =>
    noticeBackgroundStart({ chatId: chat.id, title: 'Fix it' }),
  )
  expect(words()).toContain('Started in background')
  await press('Open')
  expect(onOpen).toHaveBeenCalledWith(chat.id)
  expect(words()).toBe('')
})

it('keeps a reason until it is dismissed', async () => {
  await render()
  await act(async () =>
    noticeBackgroundStart({
      chatId: chat.id,
      title: 'Fix it',
      reason: 'disk full',
    }),
  )
  expect(words()).toContain('Not sent: disk full')
  await press('Dismiss notice')
  expect(words()).toBe('')
})

it('keeps a question that waits in the chat until it is answered', async () => {
  vi.useFakeTimers()
  try {
    await render()
    await act(async () =>
      noticeBackgroundStart({
        chatId: chat.id,
        title: 'Fix it',
        asks: 'Setup',
        holds: true,
      }),
    )
    await act(async () => vi.advanceTimersByTime(60_000))
    // To look at it is no answer, and neither is that the chat has started.
    await press('Open')
    expect(onOpen).toHaveBeenCalledWith(chat.id)
    await act(async () =>
      noticeBackgroundStart({ chatId: chat.id, title: 'Fix it' }),
    )
    expect(words()).toContain('Setup waits for your answer there')
    expect(words()).toContain('The message goes out after it')
    await act(async () => dismissBackgroundNotice(chat.id))
    expect(words()).toBe('')
  } finally {
    vi.useRealTimers()
  }
})
