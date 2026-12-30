// @vitest-environment jsdom

import { readFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'
import { GhosttyTerminalCore } from './src/core'
import { TOUCH_KEYS, withModifier } from './touch-keys'
import { xtermKey } from './xterm-fallback'

/** The engine itself, read from disk. */
function engine() {
  const colour = { r: 0, g: 0, b: 0 }
  return GhosttyTerminalCore.create(
    12,
    3,
    8,
    16,
    { foreground: colour, background: colour, cursor: colour },
    () => {},
    async (name) =>
      Uint8Array.from(
        await readFile(fileURLToPath(import.meta.resolve(`./vendor/${name}`))),
      ).buffer,
  )
}

describe('withModifier', () => {
  it('makes a control byte of a letter, in either case', () => {
    expect(withModifier('c', 'ctrl')).toBe('\x03')
    expect(withModifier('C', 'ctrl')).toBe('\x03')
    expect(withModifier('z', 'ctrl')).toBe('\x1a')
    expect(withModifier('[', 'ctrl')).toBe('\x1b')
  })

  it('sends for a digit what xterm sends', () => {
    const sent = [...'0123456789'].map((digit) => withModifier(digit, 'ctrl'))
    expect(sent).toEqual([
      ...['0', '1', '\x00', '\x1b', '\x1c'],
      ...['\x1d', '\x1e', '\x1f', '\x7f', '9'],
    ])
  })

  it('puts Escape before a character for Alt', () => {
    expect(withModifier('b', 'alt')).toBe('\x1bb')
  })

  it('leaves a word alone, and what has no such form', () => {
    for (const data of ['', 'clear', '\x1b[200~x\x1b[201~']) {
      expect(withModifier(data, 'ctrl')).toBe(data)
      expect(withModifier(data, 'alt')).toBe(data)
    }
    // Enter for a new line, and Backspace for a word.
    expect(withModifier('\r', 'alt')).toBe('\x1b\r')
    expect(withModifier('\x7f', 'alt')).toBe('\x1b\x7f')
    expect(withModifier('\r', 'ctrl')).toBe('\r')
    expect(withModifier('1', 'ctrl')).toBe('1')
  })
})

describe('the keys in the xterm fallback', () => {
  const sent = (id: string, held = {}, applicationKeys = false) => {
    const key = TOUCH_KEYS.find((one) => one.id === id)
    if (!key || 'modifier' in key) throw new Error(`no key ${id}`)
    return xtermKey({ ...key.press, ...held }, applicationKeys)
  }

  it('sends what xterm sends for them', () => {
    expect(sent('esc')).toBe('\x1b')
    expect(sent('tab')).toBe('\t')
    expect(sent('interrupt')).toBe('\x03')
    expect(sent('up')).toBe('\x1b[A')
    expect(sent('up', {}, true)).toBe('\x1bOA')
    expect(sent('left', { ctrlKey: true })).toBe('\x1b[1;5D')
    expect(sent('left', { altKey: true })).toBe('\x1b[1;3D')
  })

  it('and the engine sends the same, also for an arrow with Ctrl or Alt', async () => {
    const core = await engine()
    for (const mode of ['', '\x1b[?1h']) {
      core.write(mode)
      for (const key of TOUCH_KEYS) {
        if ('modifier' in key) continue
        for (const held of [{}, { ctrlKey: true }, { altKey: true }]) {
          // Beside the arrows no program waits for one of these with Ctrl or
          // Alt, and the two engines each have their own way.
          if (
            Object.keys(held).length > 0 &&
            !key.press.key.startsWith('Arrow')
          )
            continue
          const press = { ...key.press, ...held }
          expect(
            core.encodeKey(new KeyboardEvent('keydown', press)),
            `${key.id} ${JSON.stringify(held)}`,
          ).toBe(xtermKey(press, mode !== ''))
        }
      }
    }
    core.dispose()
  })

  it('Ctrl and a letter reach the program, also without the key\'s place', async () => {
    const core = await engine()
    for (const code of ['KeyC', '']) {
      const press = new KeyboardEvent('keydown', {
        key: 'c',
        code,
        ctrlKey: true,
      })
      expect(core.encodeKey(press), code).toBe('\x03')
    }
    core.dispose()
  })
})
