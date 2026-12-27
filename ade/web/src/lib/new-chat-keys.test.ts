// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { onChatDialogRequest } from './chat-requests'
import { newChatKeys } from './new-chat-keys'

const requested = vi.fn()
const off = onChatDialogRequest(requested)
afterEach(() => requested.mockReset())

it('closes the palette, then opens the chat', () => {
  const order: string[] = []
  requested.mockImplementation((dialog) => order.push(dialog))
  newChatKeys({
    closePalette: () => order.push('close'),
    openChat: () => order.push('open'),
    covered: false,
  })['chat.newLocal']()
  expect(order).toEqual(['close', 'open', 'new-chat-here'])
})

it('does nothing while Settings covers the workspace', () => {
  const closePalette = vi.fn()
  const openChat = vi.fn()
  const keys = newChatKeys({ closePalette, openChat, covered: true })
  keys['chat.newLocal']()
  keys['chat.newWithoutProject']()
  for (const spy of [closePalette, openChat, requested])
    expect(spy).not.toHaveBeenCalled()
  off()
})
