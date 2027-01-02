// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { engineUi } from '@/components/engine/engine-ui'
import { isConnectionGone, onEngineReturned } from '@/lib/engine-return'
import { getIiiClient, type IIIConnectionState } from '@/lib/iii-client'
import { holdReload, RELOAD_HELD_AT_MOST_MS } from '@/lib/reload-hold'
import {
  ENGINE_BACK_RELOAD_MS,
  ENGINE_LOST_GRACE_MS,
  ENGINE_PROBE_RETRY_MS,
  EngineDisconnectOverlay,
} from './EngineDisconnectOverlay'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/backend', () => ({ getDefaultBackend: () => ({ id: 'real' }) }))

let root: Root
let host: HTMLDivElement
let setState: (state: IIIConnectionState) => void
const call = vi.fn()
const off = vi.fn()
const reload = vi.fn()
let connection: object

const overlay = () => document.querySelector('[data-engine-overlay]')

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  host = document.createElement('div')
  host.id = 'root'
  document.body.append(host)
  root = createRoot(host)
  Object.defineProperty(navigator, 'onLine', {
    configurable: true,
    value: true,
  })
  vi.clearAllMocks()
  connection = { wsUrl: 'ws://localhost:5173/ws' }
  call.mockResolvedValue({ workers: [] })
  vi.mocked(getIiiClient).mockResolvedValue({
    get connection() {
      return connection
    },
    call,
    addSocketStateListener: (listener: typeof setState) => {
      setState = listener
      listener('connecting')
      return off
    },
  } as never)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

async function mount() {
  await act(async () =>
    root.render(<EngineDisconnectOverlay reload={reload} />),
  )
}

async function change(state: IIIConnectionState) {
  await act(async () => setState(state))
}

async function advance(ms: number) {
  await act(async () => vi.advanceTimersByTime(ms))
}

describe('engine disconnect overlay', () => {
  it('leaves boot without an engine to the connection notice', async () => {
    await mount()
    await change('reconnecting')
    await advance(ENGINE_LOST_GRACE_MS * 5)
    expect(overlay()).toBeNull()
  })

  it('ignores a drop that heals within the grace period', async () => {
    await mount()
    await change('connected')
    await change('disconnected')
    await advance(ENGINE_LOST_GRACE_MS / 2)
    await change('connected')
    await advance(ENGINE_LOST_GRACE_MS * 2)
    expect(overlay()).toBeNull()
    // The first-answer check, and whether it is still the same engine.
    expect(call).toHaveBeenCalledTimes(2)
    expect(reload).not.toHaveBeenCalled()
  })

  it('stays out of the way when the socket opened but the engine never answered', async () => {
    // The ADE's proxy accepts the socket, then its dial to a stopped engine fails.
    call.mockRejectedValueOnce(new Error('timed out'))
    await mount()
    await change('connected')
    await change('disconnected')
    await change('reconnecting')
    await advance(ENGINE_LOST_GRACE_MS * 3)
    expect(overlay()).toBeNull()
  })

  it('leaves the workspace to read while the engine is lost, and covers it for the reload', async () => {
    await mount()
    await change('connected')
    await change('disconnected')
    await change('reconnecting')
    await advance(ENGINE_LOST_GRACE_MS)
    expect(overlay()?.textContent).toContain('Connection lost')
    expect(overlay()?.textContent).toContain('Local engine · 5173')
    expect(host.inert).toBeFalsy()
    expect(isConnectionGone()).toBe(true)

    await change('connected')
    expect(call).toHaveBeenCalledWith(
      'engine::workers::list',
      {},
      expect.objectContaining({ timeoutMs: expect.any(Number) }),
    )
    expect(overlay()?.textContent).toContain('Engine is back')
    expect(host.inert).toBe(true)
    // What was written meanwhile can be saved before the reload.
    expect(isConnectionGone()).toBe(false)
    expect(reload).not.toHaveBeenCalled()
    await advance(ENGINE_BACK_RELOAD_MS)
    expect(reload).toHaveBeenCalledOnce()
  })

  describe('back after a break of the connection alone', () => {
    const ade = (id: string) => ({ workers: [{ name: 'ade', id }] })
    const returned = vi.fn()
    let stop: () => void

    beforeEach(() => {
      returned.mockClear()
      stop = onEngineReturned((...told) => {
        // What waited for the connection goes on in this very moment.
        expect(isConnectionGone()).toBe(false)
        returned(...told)
      })
      call.mockResolvedValue(ade('a1'))
    })
    afterEach(() => stop())

    async function outage() {
      await change('disconnected')
      await advance(ENGINE_LOST_GRACE_MS)
      expect(overlay()?.textContent).toContain('Connection lost')
      await change('connected')
    }

    it('stays, and has everybody read again', async () => {
      await mount()
      await change('connected')
      await outage()
      expect(overlay()).toBeNull()
      expect(isConnectionGone()).toBe(false)
      expect(returned).toHaveBeenCalledOnce()
      await advance(ENGINE_BACK_RELOAD_MS * 2)
      expect(reload).not.toHaveBeenCalled()

      // And the next one, too.
      await outage()
      expect(returned).toHaveBeenCalledTimes(2)
      expect(reload).not.toHaveBeenCalled()
    })

    it('reloads when the engine was started anew', async () => {
      await mount()
      await change('connected')
      call.mockResolvedValue(ade('a2'))
      await outage()
      expect(overlay()?.textContent).toContain('Engine is back')
      await advance(ENGINE_BACK_RELOAD_MS)
      expect(reload).toHaveBeenCalledOnce()
      expect(returned).not.toHaveBeenCalled()
    })

    describe('with work the browser would ask about', () => {
      const ask = (event: Event) => event.preventDefault()
      beforeEach(() => window.addEventListener('beforeunload', ask))
      afterEach(() => window.removeEventListener('beforeunload', ask))

      it('reloads, so the browser asks', async () => {
        await mount()
        await change('connected')
        await outage()
        await advance(ENGINE_BACK_RELOAD_MS)
        expect(reload).toHaveBeenCalledOnce()
        expect(returned).not.toHaveBeenCalled()
      })

      it('reads again after a blink all the same', async () => {
        await mount()
        await change('connected')
        await blink()
        expect(returned).toHaveBeenCalledExactlyOnceWith(true)
        await advance(ENGINE_BACK_RELOAD_MS)
        expect(reload).not.toHaveBeenCalled()
      })
    })

    /** Or a night asleep, of which the browser hears only when it wakes. */
    async function blink() {
      await change('disconnected')
      await advance(ENGINE_LOST_GRACE_MS / 2)
      await change('connected')
      expect(overlay()?.textContent ?? '').not.toContain('disconnected')
    }

    it('has everybody read again after a blink, without covering anything', async () => {
      await mount()
      await change('connected')
      await blink()
      expect(returned).toHaveBeenCalledExactlyOnceWith(true)
      expect(overlay()).toBeNull()
      await advance(ENGINE_BACK_RELOAD_MS)
      expect(reload).not.toHaveBeenCalled()
    })

    it('drops the retry from a blink when the next one heals', async () => {
      await mount()
      await change('connected')
      call.mockRejectedValueOnce(new Error('timed out'))
      await blink()
      await blink()
      await advance(ENGINE_PROBE_RETRY_MS)
      expect(returned).toHaveBeenCalledExactlyOnceWith(true)
    })

    it('marks another loss before React paints the recovery', async () => {
      await mount()
      await change('connected')
      await change('disconnected')
      await advance(ENGINE_LOST_GRACE_MS)
      call.mockResolvedValue(ade('a2'))
      await act(async () => {
        setState('connected')
        await Promise.resolve()
        expect(isConnectionGone()).toBe(false)
        setState('disconnected')
        expect(isConnectionGone()).toBe(true)
      })
      expect(overlay()?.textContent).toContain('Connection lost')
    })

    it('asks until the engine answers after a blink', async () => {
      await mount()
      await change('connected')
      call.mockRejectedValueOnce(new Error('timed out'))
      await blink()
      expect(returned).not.toHaveBeenCalled()
      await advance(ENGINE_PROBE_RETRY_MS)
      expect(returned).toHaveBeenCalledExactlyOnceWith(true)
      expect(overlay()).toBeNull()
    })

    it('takes a blink on waking for the night it was, once', async () => {
      await mount()
      await change('connected')
      // The computer sleeps: the clock goes on, this page's timers don't.
      vi.setSystemTime(Date.now() + 8 * 60 * 60 * 1_000)
      await blink()
      expect(returned).toHaveBeenCalledExactlyOnceWith(false)
      expect(overlay()).toBeNull()
      await blink()
      expect(returned).toHaveBeenLastCalledWith(true)
      await advance(ENGINE_BACK_RELOAD_MS)
      expect(reload).not.toHaveBeenCalled()
    })

    it('takes a sleep that ended in a long break for over', async () => {
      await mount()
      await change('connected')
      vi.setSystemTime(Date.now() + 8 * 60 * 60 * 1_000)
      await change('disconnected')
      await advance(ENGINE_LOST_GRACE_MS)
      await change('connected')
      expect(returned).toHaveBeenLastCalledWith(false)
      await blink()
      expect(returned).toHaveBeenLastCalledWith(true)
      expect(isConnectionGone()).toBe(false)
    })

    it('blocks held calls while the first probe after sleep waits', async () => {
      await mount()
      await change('connected')
      vi.setSystemTime(Date.now() + 8 * 60 * 60 * 1_000)
      call.mockReturnValueOnce(new Promise(() => {}))
      await blink()
      expect(isConnectionGone()).toBe(true)
    })

    it('covers the page when the connection goes again before anyone answered on waking', async () => {
      await mount()
      await change('connected')
      vi.setSystemTime(Date.now() + 8 * 60 * 60 * 1_000)
      call.mockReturnValue(new Promise(() => {}))
      await blink()
      expect(overlay()).toBeNull()
      await change('disconnected')
      expect(overlay()?.textContent).toContain('Connection lost')
      expect(returned).not.toHaveBeenCalled()
    })

    it('remembers a restart behind a blink that a second ADE hid', async () => {
      const two = (mine: string) => ({
        workers: [...ade(mine).workers, ...ade('b1').workers],
      })
      call.mockResolvedValue(two('a1'))
      await mount()
      await change('connected')
      call.mockResolvedValue(two('a2'))
      await blink()
      expect(returned).toHaveBeenCalledExactlyOnceWith(true)
      await outage()
      await advance(ENGINE_BACK_RELOAD_MS)
      expect(reload).toHaveBeenCalledOnce()
    })

    it('does not take a hidden tab, whose timers run once a minute, for sleep', async () => {
      await mount()
      await change('connected')
      vi.setSystemTime(Date.now() + 60_000)
      await blink()
      expect(returned).toHaveBeenCalledExactlyOnceWith(true)
    })

    it.each([
      [
        'another ADE left long ago',
        { workers: [...ade('a1').workers, ...ade('b1').workers] },
        {},
      ],
      [
        'the engine is a saved one',
        ade('a2'),
        { saved: { id: 'e', name: 'Far' } },
      ],
    ])('does not reload after a blink when %s', async (_, first, where) => {
      connection = { wsUrl: 'ws://far/ws', ...where }
      call.mockResolvedValueOnce(first)
      await mount()
      await change('connected')
      await blink()
      expect(returned).toHaveBeenCalledExactlyOnceWith(true)
      await advance(ENGINE_BACK_RELOAD_MS)
      expect(reload).not.toHaveBeenCalled()
    })

    it('reloads when the engine was started anew behind a blink', async () => {
      await mount()
      await change('connected')
      call.mockResolvedValue(ade('a2'))
      await blink()
      await advance(ENGINE_BACK_RELOAD_MS)
      expect(reload).toHaveBeenCalledOnce()
      expect(returned).not.toHaveBeenCalled()
    })

    it('reloads on a saved engine: its list does not know who serves this page', async () => {
      connection = { wsUrl: 'ws://far/ws', saved: { id: 'e', name: 'Far' } }
      await mount()
      await change('connected')
      await outage()
      await advance(ENGINE_BACK_RELOAD_MS)
      expect(reload).toHaveBeenCalledOnce()
    })
  })

  describe('while something is not saved yet', () => {
    let saved: () => void
    beforeEach(async () => {
      holdReload(
        new Promise<void>((resolve) => {
          saved = resolve
        }),
      )
      await mount()
      await change('connected')
      await change('disconnected')
      await advance(ENGINE_LOST_GRACE_MS)
      await change('connected')
      await advance(ENGINE_BACK_RELOAD_MS)
    })
    afterEach(() => saved())

    it('reloads after it, not before', async () => {
      expect(reload).not.toHaveBeenCalled()
      await act(async () => saved())
      expect(reload).toHaveBeenCalledOnce()
    })

    it('reloads after a while when it does not end', async () => {
      await advance(RELOAD_HELD_AT_MOST_MS - 1)
      expect(reload).not.toHaveBeenCalled()
      await advance(1)
      expect(reload).toHaveBeenCalledOnce()
    })

    it('does not reload when the engine is gone again by then', async () => {
      await change('disconnected')
      await act(async () => saved())
      expect(reload).not.toHaveBeenCalled()
    })

    it('reloads once when the engine was gone again in between', async () => {
      await change('disconnected')
      await change('connected')
      await advance(ENGINE_BACK_RELOAD_MS)
      await act(async () => saved())
      expect(reload).toHaveBeenCalledOnce()
    })
  })

  it('does not reload on a socket that opens without an engine behind it', async () => {
    await mount()
    await change('connected')
    await change('disconnected')
    await advance(ENGINE_LOST_GRACE_MS)
    // The ADE worker's proxy accepts the socket, then the engine dial fails.
    call.mockRejectedValueOnce(new Error('timed out'))
    await change('connected')
    await advance(ENGINE_BACK_RELOAD_MS * 2)
    expect(reload).not.toHaveBeenCalled()
    expect(overlay()?.textContent).toContain('Connection lost')

    // Still connected: probe again, and this time the engine answers.
    await advance(ENGINE_PROBE_RETRY_MS)
    // The first-answer check, the refused probe, then this one.
    expect(call).toHaveBeenCalledTimes(3)
    await advance(ENGINE_BACK_RELOAD_MS)
    expect(reload).toHaveBeenCalledOnce()
  })

  it('asks at once on a new socket when the old one took the question with it', async () => {
    await mount()
    await change('connected')
    await change('disconnected')
    await advance(ENGINE_LOST_GRACE_MS)
    // Nobody is behind this socket yet, and it closes again.
    call.mockReturnValue(new Promise(() => {}))
    await change('connected')
    await change('disconnected')
    call.mockResolvedValue({ workers: [] })
    await change('connected')
    expect(overlay()?.textContent).toContain('Engine is back')
  })

  it('steps aside for the engine list, and offers no reload that takes words with it', async () => {
    await mount()
    await change('connected')
    await change('failed')
    await advance(ENGINE_LOST_GRACE_MS)
    const buttons = [...(overlay()?.querySelectorAll('button') ?? [])]
    expect(buttons.map((b) => b.textContent)).toEqual(['Switch engine'])
    // The engine list stays reachable while the engine is down: the card
    // steps aside for the engines dialog and comes back when it closes.
    await act(async () => buttons[0]?.click())
    expect(overlay()).toBeNull()
    await act(async () => engineUi.closeList())
    expect(overlay()).not.toBeNull()
    await act(async () =>
      root.render(<EngineDisconnectOverlay enabled={false} />),
    )
    expect(overlay()).toBeNull()
    expect(isConnectionGone()).toBe(false)
    expect(off).toHaveBeenCalledOnce()
  })
})
