// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { copyTextToClipboard } from '@/lib/clipboard'
import { removeSavedEngine, upsertSavedEngine } from '@/lib/engines'
import { getIiiClient, type IIIConnectionState } from '@/lib/iii-client'
import { describeMachine, forgetSaid } from '@/lib/ui-slots'
import {
  connectionStatusLabel,
  EngineIndicator,
  engineAddress,
  engineDisplay,
  engineHostLabel,
} from './EngineIndicator'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/clipboard', () => ({
  copyTextToClipboard: vi.fn().mockResolvedValue(true),
}))
vi.mock('@/lib/backend', () => ({ getDefaultBackend: () => ({ id: 'real' }) }))

describe('engineHostLabel', () => {
  it('names an engine by host and port, without scheme or path', () => {
    expect(engineHostLabel('ws://127.0.0.1:49134')).toBe('127.0.0.1:49134')
    expect(engineHostLabel('wss://iii.example.com:1234/path')).toBe(
      'iii.example.com:1234',
    )
    expect(engineHostLabel('wss://iii.example.com/ws')).toBe('iii.example.com')
    expect(engineHostLabel('not a url')).toBe('not a url')
  })

  it('prefers the engine the ADE worker reported over the page proxy', () => {
    expect(
      engineAddress({
        wsUrl: 'ws://localhost:5180/ws',
        engineUrl: 'ws://127.0.0.1:49134',
      }),
    ).toBe('ws://127.0.0.1:49134')
    expect(engineAddress({ wsUrl: 'ws://localhost:5180/ws' })).toBe(
      'ws://localhost:5180/ws',
    )
  })

  it('spells every connection state', () => {
    expect(connectionStatusLabel('connected')).toBe('Connected')
    expect(connectionStatusLabel('connecting')).toBe('Connecting…')
    expect(connectionStatusLabel('reconnecting')).toBe('Reconnecting…')
    expect(connectionStatusLabel('failed')).toBe('Unable to connect')
  })
})

describe('engineDisplay', () => {
  it('calls an engine on this machine local and keeps its port', () => {
    expect(engineDisplay('ws://127.0.0.1:49150')).toEqual({
      name: 'Local engine',
      port: '49150',
      local: true,
    })
    expect(engineDisplay('ws://localhost:49150').local).toBe(true)
    expect(engineDisplay('wss://iii.example.com/ws')).toEqual({
      name: 'iii.example.com',
      port: null,
      local: false,
    })
  })
})

describe('EngineIndicator', () => {
  let root: Root
  let host: HTMLDivElement
  let changeConnection: (state: IIIConnectionState) => void
  const off = vi.fn()

  beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    host = document.createElement('div')
    document.body.append(host)
    root = createRoot(host)
    vi.clearAllMocks()
    vi.mocked(getIiiClient).mockResolvedValue({
      connection: {
        wsUrl: 'ws://localhost:5180/ws',
        namespace: 'project-a',
        engineUrl: 'ws://127.0.0.1:49134',
      },
      addConnectionStateListener: (listener: typeof changeConnection) => {
        changeConnection = listener
        listener('connecting')
        return off
      },
    } as never)
  })

  afterEach(async () => {
    await act(async () => root.unmount())
    host.remove()
    vi.unstubAllGlobals()
  })

  it('names the engine and its state in the header pill', async () => {
    await act(async () => {
      root.render(<EngineIndicator />)
    })
    const trigger = host.querySelector('button')
    // A local engine reads as one, by its port; not yet connected, it says so.
    expect(trigger?.textContent).toBe('Local engine · 49134 · Connecting…')
    expect(trigger?.getAttribute('aria-label')).toBe(
      'Engine: 127.0.0.1:49134, Connecting…',
    )

    await act(async () => changeConnection('connected'))
    expect(trigger?.textContent).toBe('Local engine · 49134')
    expect(trigger?.getAttribute('aria-label')).toBe(
      'Engine: 127.0.0.1:49134, Connected',
    )
    expect(host.querySelector('.bg-ok')).not.toBeNull()
  })

  // Review on #1760: every value in the popover is something to paste.
  it('puts a copy button beside each value in the popover', async () => {
    await act(async () => {
      root.render(<EngineIndicator />)
    })
    await act(async () => host.querySelector('button')?.click())
    const copy = (name: string) =>
      document.querySelector<HTMLButtonElement>(`button[aria-label="${name}"]`)
    expect(copy('Copy the engine URL')).not.toBeNull()
    expect(copy('Copy the namespace')).not.toBeNull()
    expect(copy("Copy the page's WebSocket URL")).not.toBeNull()
    await act(async () => copy('Copy the namespace')?.click())
    expect(copyTextToClipboard).toHaveBeenCalledWith('project-a')
    expect(copy('Copied the namespace')).not.toBeNull()
    await act(async () => copy('Copy the engine URL')?.click())
    expect(copyTextToClipboard).toHaveBeenLastCalledWith('ws://127.0.0.1:49134')
  })

  it('does not claim Copied when the clipboard write fails', async () => {
    vi.mocked(copyTextToClipboard).mockResolvedValueOnce(false)
    await act(async () => {
      root.render(<EngineIndicator />)
    })
    await act(async () => host.querySelector('button')?.click())
    const copy = (name: string) =>
      document.querySelector<HTMLButtonElement>(`button[aria-label="${name}"]`)
    await act(async () => copy('Copy the namespace')?.click())
    expect(copy('Copied the namespace')).toBeNull()
    expect(copy('Copy the namespace')).not.toBeNull()
  })

  it('picks the engine up once a failed bootstrap recovers', async () => {
    vi.useFakeTimers()
    try {
      const client = await vi.mocked(getIiiClient)()
      vi.mocked(getIiiClient)
        .mockReset()
        .mockRejectedValueOnce(new Error('runtime down'))
        .mockResolvedValue(client)
      await act(async () => {
        root.render(<EngineIndicator />)
      })
      const trigger = host.querySelector('button')
      expect(trigger?.getAttribute('aria-label')).toContain('Unable to connect')
      await act(async () => {
        await vi.advanceTimersByTimeAsync(1000)
      })
      expect(getIiiClient).toHaveBeenCalledTimes(2)
      expect(trigger?.getAttribute('aria-label')).toBe(
        'Engine: 127.0.0.1:49134, Connecting…',
      )
    } finally {
      vi.useRealTimers()
    }
  })

  it('reads out the engine on the phone row', async () => {
    await act(async () => {
      root.render(<EngineIndicator variant="row" />)
    })
    expect(host.textContent).toContain('127.0.0.1:49134')
    expect(host.textContent).toContain('Connecting…')
    // The row opens the engines dialog: the phone's way to switch.
    expect(host.querySelector('button')?.getAttribute('aria-label')).toMatch(
      /Switch engine$/,
    )
  })

  it('says the name of the machine a worker describes, and the way to the others', async () => {
    const worker = {}
    const others = {
      label: '2 other machines',
      detail: 'Open in iii cloud',
      needs: 3,
      href: 'https://cloud.example.com/account/machines',
    }
    describeMachine(worker, { name: 'Machine A', others })
    try {
      await act(async () => root.render(<EngineIndicator />))
      await act(async () => changeConnection('connected'))
      const trigger = host.querySelector('button')
      expect(trigger?.textContent).toBe('Machine A')
      expect(trigger?.getAttribute('aria-label')).toBe(
        'This machine: Machine A, Connected',
      )
      await act(async () => changeConnection('reconnecting'))
      expect(trigger?.textContent).toBe('Machine AReconnecting…')

      await act(async () => trigger?.click())
      const popover = document.querySelector('[data-slot="popover-content"]')
      expect(popover?.textContent).toContain('You are here.')
      expect(popover?.textContent).toContain('127.0.0.1:49134')
      // Its engine is the only one: it is this machine, already named above.
      expect(popover?.querySelector('[data-engine-row]')).toBeNull()
      expect(popover?.textContent).not.toContain('Switch engine')
      expect(popover?.querySelector('[data-engine-add]')?.textContent).toBe(
        'Add engineUse another machine or iii Cloud here',
      )
      const link = popover?.querySelector('a')
      expect(link?.href).toBe(others.href)
      expect(link?.textContent).toContain('2 other machines')
      expect(link?.querySelector('[data-needs="3"]')).not.toBeNull()

      // The address comes from a worker: never a script.
      await act(async () =>
        describeMachine(worker, {
          name: 'Machine A',
          others: { ...others, href: 'javascript:alert(1)' },
        }),
      )
      expect(popover?.querySelector('a')).toBeNull()
      expect(popover?.textContent).toContain('2 other machines')
    } finally {
      await act(async () => forgetSaid(worker))
    }
    expect(host.querySelector('button')?.textContent).toContain('Local engine')
  })

  it('lists the engines once there is another one to switch to', async () => {
    upsertSavedEngine({
      id: 'e2',
      name: 'Office',
      url: 'ws://10.0.0.2:49134',
      addedAt: 1,
    })
    try {
      await act(async () => root.render(<EngineIndicator />))
      await act(async () => host.querySelector('button')?.click())
      const popover = document.querySelector('[data-slot="popover-content"]')
      expect(popover?.textContent).toContain('Switch engine')
      expect(popover?.querySelectorAll('[data-engine-row]')).toHaveLength(2)
      expect(popover?.querySelector('[data-engine-add]')).not.toBeNull()
    } finally {
      removeSavedEngine('e2')
    }
  })

  it('renders nothing for a backend without an engine', async () => {
    await act(async () => {
      root.render(<EngineIndicator enabled={false} />)
    })
    expect(host.innerHTML).toBe('')
    expect(getIiiClient).not.toHaveBeenCalled()
  })

  it('releases the connection listener on unmount', async () => {
    await act(async () => {
      root.render(<EngineIndicator />)
    })
    await act(async () => root.unmount())
    expect(off).toHaveBeenCalled()
    root = createRoot(host)
  })
})
