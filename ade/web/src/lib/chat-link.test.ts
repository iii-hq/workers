// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  chatLink,
  followMessageLinks,
  leaveMessageAddress,
  messageLink,
} from './chat-link'
import { setChatWindowSessionForTests } from './chat-window-identity'
import { clearChatMessageFocus, getChatMessageFocus } from './trace-links'

describe('a link to a chat or a message', () => {
  it('is the address of the chat on this console, without its query', () => {
    window.history.replaceState(null, '', '/console/?x=1#/configuration')
    const console = `${window.location.origin}/console/`
    expect(chatLink('s_1')).toBe(`${console}#/chat/s_1`)
    expect(messageLink('s_1', 'e_2:0')?.()).toBe(
      `${console}#/chat/s_1?message=e_2`,
    )
  })

  it('waits until the transcript has the message', () => {
    expect(messageLink('s_1', 'msg-5')).toBeNull()
    expect(messageLink(null, 'e_2')).toBeNull()
  })
})

describe('following a link to a message', () => {
  let stop = () => {}
  const address = (hash: string) => window.history.replaceState(null, '', hash)
  const go = (hash: string) => {
    address(hash)
    window.dispatchEvent(new HashChangeEvent('hashchange'))
    vi.runAllTimers()
  }
  beforeEach(() => {
    vi.useFakeTimers()
    const left = getChatMessageFocus()
    if (left) clearChatMessageFocus(left.id)
    setChatWindowSessionForTests('s_1')
  })
  afterEach(() => {
    stop()
    setChatWindowSessionForTests()
    vi.useRealTimers()
  })

  it('asks for the message, and leaves its address once it is reached', () => {
    address('#/chat/s_1?message=e_2')
    stop = followMessageLinks()
    expect(getChatMessageFocus()).toMatchObject({
      sessionId: 's_1',
      entryId: 'e_2',
    })
    // Not before: a reload would lose the message.
    expect(window.location.hash).toBe('#/chat/s_1?message=e_2')
    leaveMessageAddress('s_1', 'e_other')
    expect(window.location.hash).toBe('#/chat/s_1?message=e_2')
    leaveMessageAddress('s_1', 'e_2')
    expect(window.location.hash).toBe('#/chat/s_1')
    // However the address was written.
    address('#/chat/s_1?from=mail&message=e_2')
    leaveMessageAddress('s_1', 'e_2')
    expect(window.location.hash).toBe('#/chat/s_1')
  })

  it('does so again for the same link in the open chat', () => {
    address('#/chat/s_1')
    stop = followMessageLinks()
    expect(getChatMessageFocus()).toBeUndefined()
    go('#/chat/s_1?message=e_2')
    const first = getChatMessageFocus()
    leaveMessageAddress('s_1', 'e_2')
    go('#/chat/s_1?message=e_2')
    expect(getChatMessageFocus()).toMatchObject({ entryId: 'e_2' })
    expect(getChatMessageFocus()?.id).not.toBe(first?.id)
  })

  it('does not move the chat when the change of address is taken back', () => {
    address('#/chat/s_1')
    stop = followMessageLinks()
    window.addEventListener('hashchange', () => address('#/configuration'), {
      once: true,
    })
    go('#/chat/s_1?message=e_2')
    expect(getChatMessageFocus()).toBeUndefined()
  })

  // Another chat's address reloads the page; it has to keep the message for that.
  it('leaves the address of another chat as it is', () => {
    address('#/chat/s_1')
    stop = followMessageLinks()
    go('#/chat/s_9?message=e_2')
    expect(getChatMessageFocus()).toBeUndefined()
    expect(window.location.hash).toBe('#/chat/s_9?message=e_2')
  })
})
