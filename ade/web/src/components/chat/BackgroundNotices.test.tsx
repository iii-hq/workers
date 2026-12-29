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

const render = (openId?: string) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <BackgroundNotices openId={openId} onOpen={onOpen} />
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

it('counts the chats of one question, and opens none that is on screen', async () => {
  const notice = { chatId: chat.id, title: 'Go' }
  const open = () =>
    [...document.querySelectorAll('button')].some(
      (button) => button.textContent === 'Open',
    )
  await act(async () =>
    noticeBackgroundStart({ ...notice, several: { of: 3 } }),
  )
  await render()
  expect(words()).toContain('Starting 3 chats')
  expect(open()).toBe(false)
  await act(async () =>
    noticeBackgroundStart({ ...notice, several: { of: 3, started: 2 } }),
  )
  expect(words()).toContain('2 of 3 started in background')
  expect(open()).toBe(true)
  await act(async () => noticeBackgroundStart({ ...notice, reason: 'why' }))
  await render(chat.id)
  expect(words()).toContain('Not sent: why')
  expect(open()).toBe(false)
})
