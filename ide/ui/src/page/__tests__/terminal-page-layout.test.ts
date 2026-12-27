import { describe, expect, it } from 'vitest'
import {
  createTerminalWorkspace,
  loadTerminalLayout,
  reduceTerminalWorkspace,
  savedTerminalFolder,
  saveTerminalLayout,
  terminalPageKeys,
} from '../terminal-layout'

function memoryStorage(): Storage {
  const values = new Map<string, string>()
  return {
    get length() {
      return values.size
    },
    clear: () => values.clear(),
    getItem: (key) => values.get(key) ?? null,
    key: (index) => [...values.keys()][index] ?? null,
    removeItem: (key) => void values.delete(key),
    setItem: (key, value) => void values.set(key, value),
  }
}

describe('the terminal page of a chat', () => {
  it('comes back with its splits, in the panes it had', () => {
    const store = memoryStorage()
    const { layout } = terminalPageKeys('chat-a')
    const split = reduceTerminalWorkspace(createTerminalWorkspace('/repo'), {
      type: 'pane-split',
      paneId: 'pane-1',
      newPaneId: 'pane-2',
      splitId: 'split-1',
      direction: 'horizontal',
    })
    saveTerminalLayout(store, layout, split)
    // The chat has moved to another folder: the terminals stay where they are.
    const back = loadTerminalLayout(store, layout, '/other')
    expect(back).toEqual(split)
    expect(Object.values(back.panes).map((pane) => pane.cwd)).toEqual(['/repo', '/repo'])
  })

  it('keeps the terminals of two chats apart in storage', () => {
    const store = memoryStorage()
    const a = terminalPageKeys('chat-a')
    const b = terminalPageKeys('chat-b')
    expect(a.layout).not.toBe(b.layout)
    expect(a.leases).not.toBe(b.leases)
    saveTerminalLayout(store, a.layout, createTerminalWorkspace('/a'))
    expect(loadTerminalLayout(store, b.layout, '/b')).toEqual(createTerminalWorkspace('/b'))
  })

  it('keeps nothing once the last terminal is closed, and starts new', () => {
    const store = memoryStorage()
    const { layout } = terminalPageKeys('chat-a')
    const one = createTerminalWorkspace('/repo')
    saveTerminalLayout(store, layout, one)
    const none = reduceTerminalWorkspace(one, { type: 'pane-closed', paneId: 'pane-1' })
    expect(none.tabs).toEqual([])
    saveTerminalLayout(store, layout, none)
    expect(store.length).toBe(0)
    expect(loadTerminalLayout(store, layout, '/repo')).toEqual(one)
  })

  it('opens with a new terminal when what is stored cannot be read, or nothing can be stored', () => {
    const store = memoryStorage()
    const { layout } = terminalPageKeys('chat-a')
    store.setItem(layout, '{')
    expect(loadTerminalLayout(store, layout, '/repo')).toEqual(createTerminalWorkspace('/repo'))
    expect(loadTerminalLayout(null, layout, '/repo')).toEqual(createTerminalWorkspace('/repo'))
    expect(() => saveTerminalLayout(null, layout, createTerminalWorkspace('/repo'))).not.toThrow()
  })

  it('remembers where the terminals of a chat without a folder run', () => {
    const store = memoryStorage()
    const { layout } = terminalPageKeys('chat-a')
    expect(savedTerminalFolder(store, layout)).toBeNull()
    saveTerminalLayout(store, layout, createTerminalWorkspace('/picked'))
    expect(savedTerminalFolder(store, layout)).toBe('/picked')
    expect(savedTerminalFolder(null, layout)).toBeNull()
  })
})
