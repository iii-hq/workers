import type { PageCommand } from '@iii-dev/console-ui'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount } from './bare-hooks'

vi.mock('react', async (original) => ({
  ...(await original<typeof import('react')>()),
  ...(await import('./bare-hooks')).hooks,
}))
import { terminalCommands, useTerminalCommands } from '../terminal-commands'
import { isTerminalPageKey } from '../terminal-keys'

afterEach(() => vi.unstubAllGlobals())

const verbs = () => ({ create: vi.fn(), split: vi.fn(), close: vi.fn(), find: vi.fn(), canFind: vi.fn(() => true), step: vi.fn() })

describe('the terminal keys', () => {
  it('act on the verbs of the moment, not on those they were registered with', () => {
    const first = verbs()
    const second = verbs()
    let latest = first
    const commands = terminalCommands(() => latest, () => true)
    latest = second
    for (const command of commands) command.run()
    expect(second.create).toHaveBeenCalledOnce()
    expect(second.split.mock.calls).toEqual([['horizontal'], ['vertical']])
    expect(second.close).toHaveBeenCalledOnce()
    expect(second.find).toHaveBeenCalledOnce()
    expect(second.step.mock.calls).toEqual([[1], [-1]])
    expect(first.create).not.toHaveBeenCalled()
  })

  it('leave Ctrl+D to the shell, and what a browser keeps to the browser', () => {
    const keys = (platform: 'mac' | 'other') =>
      terminalCommands(verbs, () => true).flatMap(({ shortcut }) =>
        typeof shortcut === 'string' ? [shortcut] : (shortcut?.[platform] ?? []),
      )
    expect(keys('mac')).toContain('Mod+D')
    expect(keys('other')).not.toContain('Mod+D')
    expect(keys('other')).not.toContain('Ctrl+D')
    for (const platform of ['mac', 'other'] as const) {
      expect(new Set(keys(platform)).size).toBe(7)
      for (const reserved of ['Mod+T', 'Mod+N', 'Mod+W', 'Mod+Shift+W']) expect(keys(platform)).not.toContain(reserved)
    }
    // Off a Mac Ctrl is the browser's own modifier.
    expect(keys('other')).not.toContain('Ctrl+Shift+W')
  })

  it('are off where the terminal does not have the keyboard', () => {
    const [command] = terminalCommands(verbs, () => false)
    expect(command?.enabled?.()).toBe(false)
  })

  it('beside an editor count only while the terminal has the keyboard', () => {
    const inside = {}
    const element = { current: { contains: (node: unknown) => node === inside } as unknown as HTMLElement }
    const registered = (focusOnly: boolean) => {
      let rows: readonly PageCommand[] = []
      const commands = {
        register: (next: readonly PageCommand[]) => {
          rows = next
          return () => undefined
        },
      }
      mount(() => useTerminalCommands(commands, verbs(), element, focusOnly), undefined)
      return () => rows.every((row) => row.enabled?.())
    }
    const beside = registered(true)
    const alone = registered(false)
    vi.stubGlobal('document', { activeElement: {} })
    expect(beside()).toBe(false)
    expect(alone()).toBe(true)
    vi.stubGlobal('document', { activeElement: inside })
    expect(beside()).toBe(true)
  })

  it("reach the page from the pane's own xterm, and every other key the shell", () => {
    const press = (code: string, held = '', mac = false) =>
      isTerminalPageKey(
        {
          key: code.replace('Key', '').toLowerCase(),
          code,
          metaKey: held.includes('meta'),
          ctrlKey: held.includes('ctrl'),
          altKey: held.includes('alt'),
          shiftKey: held.includes('shift'),
        },
        mac,
      )
    expect(press('Backquote', 'ctrl')).toBe(true)
    expect(press('Equal', 'alt shift')).toBe(true)
    expect(press('KeyX', 'alt shift')).toBe(true)
    expect(press('BracketLeft', 'ctrl alt')).toBe(true)
    expect(press('KeyD', 'meta', true)).toBe(true)
    expect(press('KeyJ', 'meta', true)).toBe(true)
    expect(press('KeyF', 'meta', true)).toBe(true)
    expect(press('KeyF', 'ctrl shift')).toBe(true)
    // Dvorak types a Q where X is.
    const held = { metaKey: false, ctrlKey: false, altKey: true, shiftKey: true }
    expect(isTerminalPageKey({ key: 'Q', code: 'KeyX', ...held }, false)).toBe(false)
    expect(isTerminalPageKey({ key: 'X', code: 'KeyB', ...held }, false)).toBe(true)
    for (const [code, held] of [
      ['KeyD', 'ctrl'],
      ['KeyF', 'ctrl'],
      ['KeyC', 'ctrl'],
      ['BracketLeft', 'ctrl'],
      ['KeyX', 'alt'],
      ['KeyA', ''],
    ])
      expect(press(code, held), code).toBe(false)
  })

  it('leave find to the browser where the terminal cannot be searched', () => {
    const at = { ...verbs(), canFind: vi.fn(() => false) }
    const commands = terminalCommands(
      () => at,
      () => true,
    )
    const enabled = (id: string) => commands.find((command) => command.id === id)?.enabled?.()
    expect(enabled('terminal-find')).toBe(false)
    expect(enabled('terminal-new')).toBe(true)
    at.canFind.mockReturnValue(true)
    expect(enabled('terminal-find')).toBe(true)
  })
})
