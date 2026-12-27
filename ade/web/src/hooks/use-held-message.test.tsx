// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  forgetPageForTests,
  holdMessage,
  holdOn,
  isMessageHeld,
} from '@/lib/held-message'
import type { Conversation } from '@/types/chat'
import { useHeldMessage } from './use-held-message'

let root: Root
const onBack = vi.fn()
function Chat({ id }: { id: string | null }) {
  useHeldMessage(id, { onBack })
  return null
}
const open = (id: string | null) =>
  act(async () => root.render(<Chat key={id} id={id} />))

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  sessionStorage.clear()
  forgetPageForTests()
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})

it('gives back the message a reload kept from going out, once', async () => {
  holdMessage({ id: 'c' } as Conversation, 'Go', [])
  holdOn('c')
  // This page still sends it.
  await open('c')
  expect(onBack).not.toHaveBeenCalled()
  forgetPageForTests()
  await open(null)
  await open('c')
  expect(onBack).toHaveBeenCalledExactlyOnceWith({
    text: 'Go',
    attachments: [],
    unsure: false,
  })
  // Held until the session has it as its draft.
  expect(isMessageHeld('c')).toBe(true)
  await open(null)
  await open('c')
  expect(onBack).toHaveBeenCalledOnce()
})
