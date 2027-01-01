// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { copyTextToClipboard } from '@/lib/clipboard'
import {
  changeEngine,
  removeSavedEngine,
  upsertSavedEngine,
} from '@/lib/engines'
import { getIiiClient, type IIIConnectionState } from '@/lib/iii-client'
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

  it('shows the name the person gave the home engine', async () => {
    changeEngine('home', { name: 'Studio' })
    await act(async () => {
      root.render(<EngineIndicator />)
    })
    expect(host.querySelector('button')?.textContent).toBe(
      'Studio · 49134 · Connecting…',
    )
    expect(host.querySelector('button')?.getAttribute('aria-label')).toMatch(
      /^Engine: Studio, 127/,
    )
    changeEngine('home', { name: '' })
  })

  it('offers no engine that is switched off, and leads to all of them', async () => {
    const engine = { url: 'ws://10.0.0.2:1', addedAt: 1 }
    upsertSavedEngine({ ...engine, id: 'on', name: 'Rack' })
    upsertSavedEngine({ ...engine, id: 'off', name: 'Attic', off: true })
    await act(async () => {
      root.render(<EngineIndicator />)
    })
    await act(async () => host.querySelector('button')?.click())
    expect(document.body.textContent).toContain('Rack')
    expect(document.body.textContent).not.toContain('Attic')
    await act(async () =>
      document
        .querySelector<HTMLButtonElement>('[data-engine-manage]')
        ?.click(),
    )
    expect(window.location.hash).toBe('#/configuration/engines')
    window.location.hash = ''
    removeSavedEngine('on')
    removeSavedEngine('off')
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
