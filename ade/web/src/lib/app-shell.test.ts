// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest'
import { bootShell, leavesShell } from './app-shell'
import { setChatWindowSessionForTests } from './chat-window-identity'

afterEach(() => setChatWindowSessionForTests(null))

describe('an address that reloads the page', () => {
  it("is another chat's, and the main window's, in a chat's window", () => {
    setChatWindowSessionForTests('s_1')
    // Also with settings open: the hash says nothing about the chat then.
    const shell = bootShell('#/configuration')
    expect(shell).toBe('chat:s_1')
    for (const hash of ['#/chat/s_2', '#/', '', '#/traces', '#/worker/ide'])
      expect(leavesShell(shell, hash)).toBe(true)
    for (const hash of ['#/chat/s_1', '#/configuration/workers/shell'])
      expect(leavesShell(shell, hash)).toBe(false)
  })

  it("is not a deep link, which a chat's window passes on", () => {
    setChatWindowSessionForTests('s_1')
    expect(leavesShell('chat:s_1', '#/workers')).toBe(false)
  })

  it('is a chat or a standalone page in the main window, as before', () => {
    setChatWindowSessionForTests(null)
    const shell = bootShell('')
    expect(shell).toBe('app')
    expect(leavesShell(shell, '#/chat/s_1')).toBe(true)
    expect(leavesShell(shell, '#/worker/ide')).toBe(true)
    for (const hash of ['#/workers', '#/chat', '#/configuration', '#/'])
      expect(leavesShell(shell, hash)).toBe(false)
    expect(leavesShell(bootShell('#/traces'), '#/')).toBe(true)
  })
})
