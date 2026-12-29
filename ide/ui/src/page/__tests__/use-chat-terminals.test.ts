import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

// The hook driven by hand, there is no DOM here: slots keep refs, state and
// effect deps across renders, as React does.
const react = vi.hoisted(() => ({
  slots: [] as unknown[],
  at: 0,
  effects: [] as Array<() => unknown>,
}))

vi.mock('react', () => {
  const slot = <T>(init: () => T): T => {
    const at = react.at++
    if (!(at in react.slots)) react.slots[at] = init()
    return react.slots[at] as T
  }
  return {
    useRef: (current: unknown) => slot(() => ({ current })),
    useState: (initial: unknown) => {
      const cell = slot(() => ({ value: initial }))
      return [cell.value, (value: unknown) => (cell.value = value)]
    },
    useEffect: (effect: () => unknown, deps: unknown[]) => {
      const cell = slot(() => ({ deps: null as unknown[] | null }))
      if (cell.deps?.every((dep, i) => dep === deps[i])) return
      cell.deps = deps
      react.effects.push(effect)
    },
  }
})

import type { TerminalSummary } from '../chat-terminals'
import {
  createTerminalWorkspace,
  reduceTerminalWorkspace,
  type TerminalWorkspaceState,
} from '../terminal-layout'
import {
  loadRecoverableTerminalLeases,
  saveRecoverableTerminalLease,
} from '../terminal-leases'
import { createTerminalOutputRouter } from '../terminal-output-router'
import { useChatTerminals } from '../use-chat-terminals'

const pageEvents = new Map<string, () => void>()

beforeEach(() => {
  react.slots = []
  pageEvents.clear()
  vi.stubGlobal('window', {
    addEventListener: (type: string, listener: () => void) => pageEvents.set(type, listener),
    removeEventListener: (type: string) => pageEvents.delete(type),
  })
})

afterEach(() => {
  vi.unstubAllGlobals()
})

const settle = () => new Promise((resolve) => setTimeout(resolve, 0))
let pages = 0

/** A worker with these terminals, and one IDE page on it. */
function page(
  terminals: Array<Partial<TerminalSummary> & { session_id: string }>,
  options: { chat?: string | null; lease?: { paneId: string; sessionId: string }; slow?: string } = {},
) {
  const sessions: TerminalSummary[] = terminals.map((terminal, at) => ({
    cwd: '/repo',
    status: 'detached',
    ui: 'shell',
    conversation_id: 'chat-a',
    opened_at_ms: at,
    exited: false,
    ...terminal,
  }))
  const calls: string[] = []
  const host = {
    iii: {
      browserId: 'console-test',
      on: () => () => undefined,
      call: async (id: string, payload: { session_id?: string }) => {
        calls.push(id.replace('shell::pty::', ''))
        if (id === 'shell::pty::sessions') return { sessions }
        const session = sessions.find((s) => s.session_id === payload.session_id)
        if (!session) throw new Error('terminal session does not exist')
        if (session.session_id === options.slow) return new Promise(() => undefined)
        session.status = id === 'shell::pty::detach' ? 'detached' : 'attached'
        return { access_key: 'key', reconnect_token: `token-${session.session_id}` }
      },
    },
  } as never
  const storageKey = `page-${++pages}`
  if (options.lease) {
    saveRecoverableTerminalLease(null, storageKey, {
      ...options.lease,
      reconnectToken: 'token',
      lastSequence: 0,
    })
  }
  const state = {
    open: true,
    workspace: createTerminalWorkspace('/repo') as TerminalWorkspaceState,
    chatRef: { current: options.chat === undefined ? 'chat-a' : options.chat },
    askedFor: new Set<string>(),
  }
  const router = createTerminalOutputRouter(host)
  let cleanups: Array<() => void> = []
  const render = () => {
    react.at = 0
    react.effects = []
    const ready = useChatTerminals({
      ...state,
      dispatch: (action) => {
        state.workspace = reduceTerminalWorkspace(state.workspace, action)
      },
      router,
      leaseStore: null,
      storageKey,
    })
    for (const effect of react.effects) {
      const cleanup = effect()
      if (typeof cleanup === 'function') cleanups.push(cleanup as () => void)
    }
    return ready
  }
  return {
    calls,
    sessions,
    state,
    render,
    unmount: () => {
      for (const cleanup of cleanups) cleanup()
      cleanups = []
    },
    hold: (paneId: string, sessionId: string) =>
      saveRecoverableTerminalLease(null, storageKey, {
        paneId,
        sessionId,
        reconnectToken: 'token',
        lastSequence: 0,
      }),
    panes: () => Object.keys(state.workspace.panes),
    leases: () => loadRecoverableTerminalLeases(null, storageKey),
  }
}

describe('useChatTerminals', () => {
  it('brings the chat its terminals back in place of a new shell', async () => {
    const ide = page([{ session_id: 'one' }, { session_id: 'two', cwd: '/repo/web' }])

    // No pane may start a shell before the worker has answered.
    expect(ide.render()).toBe(false)
    await settle()

    expect(ide.render()).toBe(true)
    expect(ide.panes()).toEqual(['pane-one', 'pane-two'])
    expect(ide.state.workspace.panes['pane-two'].cwd).toBe('/repo/web')
    // What the panes attach with, from the first frame on.
    expect(ide.leases()).toEqual([
      { paneId: 'pane-one', sessionId: 'one', reconnectToken: 'token-one', lastSequence: 0 },
      { paneId: 'pane-two', sessionId: 'two', reconnectToken: 'token-two', lastSequence: 0 },
    ])
  })

  it('leaves a terminal on another screen there and starts a new shell', async () => {
    const ide = page([
      { session_id: 'on-screen', status: 'attached' },
      { session_id: 'other-chat', conversation_id: 'chat-b' },
    ])
    ide.render()
    await settle()

    expect(ide.render()).toBe(true)
    expect(ide.calls).toEqual(['sessions'])
    expect(ide.panes()).toEqual(['pane-1'])
  })

  it('keeps its terminals when the chat changes under the open pane', async () => {
    const ide = page([{ session_id: 'one' }, { session_id: 'b', conversation_id: 'chat-b' }])
    ide.render()
    await settle()
    ide.render()
    const before = ide.state.workspace
    const calls = ide.calls.length

    ide.state.chatRef.current = 'chat-b'
    expect(ide.render()).toBe(true)
    ide.state.open = false
    ide.render()
    ide.state.open = true
    expect(ide.render()).toBe(true)
    await settle()

    expect(ide.state.workspace).toBe(before)
    expect(ide.calls).toHaveLength(calls)
  })

  it('asks nothing when the pane has terminals of its own, or no chat', async () => {
    for (const ide of [
      page([{ session_id: 'one' }], { lease: { paneId: 'pane-1', sessionId: 'own' } }),
      page([{ session_id: 'one' }], { chat: null }),
    ]) {
      react.slots = []
      ide.render()
      expect(ide.render()).toBe(true)
      await settle()
      expect(ide.calls).toEqual([])
      expect(ide.panes()).toEqual(['pane-1'])
    }
  })

  it('gives a terminal its pane back that a reload lost', async () => {
    // The page before this one held it, and no layout was saved with it.
    const ide = page([{ session_id: 'one', status: 'attached', cwd: '/repo/web' }], {
      lease: { paneId: 'pane-lost', sessionId: 'one' },
    })
    ide.render()
    await settle()

    // It attaches with the lease it has: nothing is let go of or adopted.
    expect(ide.calls).toEqual(['sessions'])
    expect(ide.panes()).toEqual(['pane-lost'])
    expect(ide.state.workspace.panes['pane-lost'].cwd).toBe('/repo/web')
    expect(ide.leases().map((lease) => lease.sessionId)).toEqual(['one'])
  })

  it('does so beside the terminals the pane has, and brings back no others', async () => {
    const ide = page([{ session_id: 'own' }, { session_id: 'lost' }, { session_id: 'hidden' }], {
      lease: { paneId: 'pane-1', sessionId: 'own' },
    })
    ide.hold('pane-lost', 'lost')
    ide.render()
    await settle()

    expect(ide.calls).toEqual(['sessions'])
    expect(ide.panes()).toEqual(['pane-1', 'pane-lost'])
    expect(ide.state.workspace.focusedPaneId).toBe('pane-1')
  })

  it('drops a lost lease whose terminal is gone', async () => {
    const ide = page([], { lease: { paneId: 'pane-lost', sessionId: 'gone' } })
    ide.render()
    await settle()

    expect(ide.panes()).toEqual(['pane-1'])
    expect(ide.leases()).toEqual([])
  })

  it('brings back an ended terminal, to be read', async () => {
    const ide = page([{ session_id: 'ended', exited: true }])
    ide.render()
    await settle()

    expect(ide.calls).toEqual(['sessions', 'adopt'])
    expect(ide.panes()).toEqual(['pane-ended'])
  })

  it('strands none when the window closes while another is still coming', async () => {
    const ide = page([{ session_id: 'one' }, { session_id: 'two' }], { slow: 'two' })
    ide.render()
    await settle()
    // The answer for one is here: its lease is kept, though no pane is yet.
    expect(ide.leases().map((lease) => lease.reconnectToken)).toEqual(['token-one'])

    pageEvents.get('pagehide')?.()

    expect(ide.calls).toEqual(['sessions', 'adopt', 'adopt', 'detach'])
    expect(ide.sessions[0].status).toBe('detached')
    expect(ide.leases()).toHaveLength(1)
  })

  it('keeps the terminal somebody asked for in front', async () => {
    const ide = page([{ session_id: 'one' }])
    ide.state.askedFor.add('pane-run')
    ide.state.workspace = reduceTerminalWorkspace(ide.state.workspace, {
      type: 'tab-created',
      tabId: 'tab-run',
      paneId: 'pane-run',
      root: '/repo',
    })
    ide.render()
    await settle()

    expect(ide.panes()).toEqual(['pane-run', 'pane-one'])
    expect(ide.state.workspace.focusedPaneId).toBe('pane-run')
  })

  it('lets go of them when the page closes before they are back', async () => {
    const ide = page([{ session_id: 'one' }])
    ide.render()
    ide.unmount()
    await settle()

    expect(ide.calls).toEqual(['sessions', 'adopt', 'detach'])
    expect(ide.sessions[0].status).toBe('detached')
    expect(ide.leases()).toEqual([])
  })

  it('brings them back after the last one here was closed by hand', async () => {
    const ide = page([])
    ide.render()
    await settle()
    ide.render()
    ide.state.workspace = reduceTerminalWorkspace(ide.state.workspace, {
      type: 'pane-closed',
      paneId: 'pane-1',
    })
    ide.state.open = false
    ide.render()
    ide.sessions.push({
      session_id: 'later',
      cwd: '/repo',
      status: 'detached',
      ui: 'shell',
      conversation_id: 'chat-a',
      opened_at_ms: 1,
      exited: false,
    })
    ide.state.open = true
    ide.render()
    await settle()

    expect(ide.panes()).toEqual(['pane-later'])
  })
})
