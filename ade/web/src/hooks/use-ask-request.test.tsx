// @vitest-environment jsdom
import { act, createRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  Popover,
  PopoverContent,
  PopoverTitle,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import type { Conversation } from '@/types/chat'
import { useAskRequest } from './use-ask-request'

const chat: Conversation = {
  id: 'chat',
  title: 'New chat',
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  draft: true,
}
const chats = [chat]
const drafts = {
  getDraftText: () => undefined,
  getDraftAttachments: () => undefined,
} as unknown as Parameters<typeof useAskRequest>[0]['drafts']
const pane = createRef<HTMLDivElement>()
const onAsk = vi.fn()
let request: (chatId: string) => void
let root: Root

/** A new chat beside a picker that stays in the page when it is closed. */
function Page({ settled, open }: { settled: boolean; open: boolean }) {
  request = useAskRequest({
    settled,
    chats,
    shownId: 'chat',
    pane,
    drafts,
    onAsk,
  })
  return (
    <div ref={pane}>
      <Popover open={open}>
        <PopoverTrigger>Agent</PopoverTrigger>
        <PopoverContent keepMounted>
          <PopoverTitle>Choose an agent</PopoverTitle>
        </PopoverContent>
      </Popover>
    </div>
  )
}
const show = (settled: boolean, open: boolean) =>
  act(async () => root.render(<Page settled={settled} open={open} />))

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  onAsk.mockClear()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

it('asks once the projects are known, with a closed dialog in the page', async () => {
  await show(false, false)
  expect(document.querySelector('[role="dialog"]')).not.toBeNull()
  await act(async () => request('chat'))
  await show(false, false)
  expect(onAsk).not.toHaveBeenCalled()
  await show(true, false)
  expect(onAsk.mock.calls).toEqual([['chat']])
})

it('never asks over a dialog that was opened meanwhile', async () => {
  await show(false, false)
  await act(async () => request('chat'))
  await show(false, true)
  await show(true, false)
  expect(onAsk).not.toHaveBeenCalled()
})
