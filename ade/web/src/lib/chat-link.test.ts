// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { chatLink, followMessageLinks, messageLink } from './chat-link'
import { setChatWindowSessionForTests } from './chat-window-identity'
import { clearChatMessageFocus, getChatMessageFocus } from './trace-links'

describe('a link to a chat or a message', () => {
  it('is the address of the chat on this console, without its query', () => {
    window.history.replaceState(null, '', '/console/?x=1#/configuration')
    expect(chatLink('s_1')).toBe(`${window.location.origin}/console/#/chat/s_1`)
    expect(messageLink('s_1', 'e_2:0')).toBe(
      `${window.location.origin}/console/#/chat/s_1?message=e_2`,
    )
  })

  it('waits until the transcript has the message', () => {
    expect(messageLink('s_1', 'msg-5')).toBeNull()
    expect(messageLink(undefined, 'e_2')).toBeNull()
  })
})

describe('following a link to a message', () => {
  let stop = () => {}
  const go = (hash: string) => {
    window.history.replaceState(null, '', hash)
    window.dispatchEvent(new HashChangeEvent('hashchange'))
  }
  beforeEach(() => {
    const left = getChatMessageFocus()
    if (left) clearChatMessageFocus(left.id)
    setChatWindowSessionForTests('s_1')
  })
  afterEach(() => {
    stop()
    setChatWindowSessionForTests()
  })

  it('asks for the message the page was opened at', () => {
    window.history.replaceState(null, '', '#/chat/s_1?message=e_2')
    stop = followMessageLinks()
    expect(getChatMessageFocus()).toMatchObject({
      sessionId: 's_1',
      entryId: 'e_2',
    })
    expect(window.location.hash).toBe('#/chat/s_1')
  })

  it('does so again for the same link in the open chat', () => {
    window.history.replaceState(null, '', '#/chat/s_1')
    stop = followMessageLinks()
    expect(getChatMessageFocus()).toBeUndefined()
    go('#/chat/s_1?message=e_2')
    const first = getChatMessageFocus()
    go('#/chat/s_1?message=e_2')
    expect(getChatMessageFocus()).toMatchObject({ entryId: 'e_2' })
    expect(getChatMessageFocus()?.id).not.toBe(first?.id)
  })

  // Another chat's address reloads the page; it has to keep the message for that.
  it('leaves the address of another chat as it is', () => {
    window.history.replaceState(null, '', '#/chat/s_1')
    stop = followMessageLinks()
    go('#/chat/s_9?message=e_2')
    expect(getChatMessageFocus()).toBeUndefined()
    expect(window.location.hash).toBe('#/chat/s_9?message=e_2')
  })
})
