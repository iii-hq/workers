import { describe, expect, it, vi } from 'vitest'
import { terminalCommands } from '../terminal-commands'

const verbs = () => ({ create: vi.fn(), split: vi.fn(), close: vi.fn(), step: vi.fn() })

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
      expect(new Set(keys(platform)).size).toBe(6)
      for (const reserved of ['Mod+T', 'Mod+N', 'Mod+W', 'Mod+Shift+W']) expect(keys(platform)).not.toContain(reserved)
    }
    // Off a Mac Ctrl is the browser's own modifier.
    expect(keys('other')).not.toContain('Ctrl+Shift+W')
  })

  it('are off where the terminal does not have the keyboard', () => {
    const [command] = terminalCommands(verbs, () => false)
    expect(command?.enabled?.()).toBe(false)
  })
})
