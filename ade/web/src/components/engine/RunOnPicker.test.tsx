// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Carry } from '@/lib/engine-switch'
import {
  changeEngine,
  pinRawStores,
  type SavedEngine,
  sayYes,
  upsertSavedEngine,
} from '@/lib/engines'

const { switchEngine } = vi.hoisted(() => ({ switchEngine: vi.fn() }))
vi.mock('@/lib/engine-switch', async (original) => ({
  ...(await original<typeof import('@/lib/engine-switch')>()),
  switchEngine,
}))
vi.mock('@/lib/engine-checks', () => ({
  checkEngines: vi.fn(async () => undefined),
  useEngineStatus: () => () => ({ phase: 'unreachable', message: 'No.' }),
}))
const { checkEngines } = await import('@/lib/engine-checks')
const { RunOnPicker } = await import('./RunOnPicker')

const rack: SavedEngine = {
  id: 'rack',
  name: 'Rack',
  url: 'ws://10.0.0.2:49134',
  addedAt: 1,
}
const carried = { hash: '#/carried-chat/x' } as Carry
let host: HTMLDivElement
let root: Root
const mount = () =>
  act(async () => root.render(<RunOnPicker carry={() => carried} />))
const trigger = () => host.querySelector<HTMLElement>('[data-run-on]')
const row = (id: string) =>
  document.querySelector<HTMLElement>(`[data-run-on-row="${id}"]`)

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  localStorage.clear()
  sessionStorage.clear()
  pinRawStores(localStorage, sessionStorage)
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
})

describe('Run on', () => {
  it('shows only where there is a second engine that is on', async () => {
    await mount()
    expect(trigger()).toBeNull()
    await act(async () => void upsertSavedEngine(rack))
    expect(trigger()).not.toBeNull()
    await act(async () => void changeEngine('rack', { off: true }))
    expect(trigger()).toBeNull()
  })

  it('asks nobody before it is opened, then the others the person said yes to', async () => {
    upsertSavedEngine(rack)
    sayYes(rack)
    upsertSavedEngine({ ...rack, id: 'new', url: 'ws://10.0.0.3:49134' })
    await mount()
    expect(checkEngines).not.toHaveBeenCalled()
    await act(async () => trigger()?.click())
    expect(checkEngines).toHaveBeenCalledWith([
      expect.objectContaining({ id: 'rack' }),
    ])
    expect(row('rack')?.textContent).toContain('Not answering')
  })

  it('takes what is written along to another one, and does nothing for this one', async () => {
    upsertSavedEngine(rack)
    await mount()
    await act(async () => trigger()?.click())
    await act(async () => row('home')?.click())
    expect(switchEngine).not.toHaveBeenCalled()
    await act(async () => trigger()?.click())
    await act(async () => row('rack')?.click())
    expect(switchEngine).toHaveBeenCalledWith(
      expect.objectContaining({ id: 'rack' }),
      { carry: carried },
    )
  })
})
