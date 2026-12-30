// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import {
  chatWindowSession,
  setChatWindowSessionForTests,
} from './chat-window-identity'

function boot(hash: string): string | null {
  window.history.replaceState(null, '', `/${hash}`)
  setChatWindowSessionForTests(undefined)
  return chatWindowSession()
}

beforeEach(() => {
  window.name = ''
})
afterEach(() => {
  boot('')
  setChatWindowSessionForTests(undefined)
})

describe('whose window this is', () => {
  it('is the chat its address names, and nobody else after a hash change', () => {
    expect(boot('#/chat/s_1')).toBe('s_1')
    window.history.replaceState(null, '', '/#/configuration')
    expect(chatWindowSession()).toBe('s_1')
  })

  it('stays the chat of a window reloaded with settings open', () => {
    boot('#/chat/a%2Fb')
    expect(boot('#/configuration/workers/shell')).toBe('a/b')
  })

  it('is a main window for settings opened in one, and gives the name back', () => {
    expect(boot('#/configuration')).toBeNull()
    boot('#/chat/s_1')
    expect(boot('#/')).toBeNull()
    expect(window.name).toBe('')
    expect(boot('#/configuration')).toBeNull()
  })

  it('leaves the name another page gave the window alone', () => {
    window.name = 'their-window'
    expect(boot('#/')).toBeNull()
    expect(window.name).toBe('their-window')
  })
})
