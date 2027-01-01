// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  __resetSwitchForTests,
  __setEngineCheckDepsForTests,
  getSwitchState,
  switchEngine,
} from '@/lib/engine-switch'
import {
  engineChoice,
  pinRawStores,
  type SavedEngine,
  upsertSavedEngine,
} from '@/lib/engines'
import { EngineHost } from './EngineHost'

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ addConnectionStateListener: () => () => {} }),
}))

const engine: SavedEngine = {
  id: 'rack',
  name: 'Rack',
  url: 'ws://10.0.0.2:49134/alice?token=s3cret',
  addedAt: 1,
}
let host: HTMLDivElement
let root: Root
const register = vi.fn(() => {
  throw new Error('no connection in this test')
})
const question = () => document.querySelector('[role="alertdialog"]')
const press = async (name: string) => {
  const button = [...(question()?.querySelectorAll('button') ?? [])].find(
    (b) => b.textContent === name,
  )
  if (!button) throw new Error(`no button ${name}`)
  await act(async () => button.click())
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => Response.json({})),
  )
  localStorage.clear()
  sessionStorage.clear()
  pinRawStores(localStorage, sessionStorage)
  register.mockClear()
  __setEngineCheckDepsForTests({ register })
  upsertSavedEngine(engine)
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await act(async () => root.render(<EngineHost enabled />))
  await act(async () => switchEngine(engineChoice(engine)))
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  __resetSwitchForTests()
  __setEngineCheckDepsForTests(null)
  vi.unstubAllGlobals()
})

it('shows the whole address without its token, and sends nothing before a yes', async () => {
  expect(question()?.textContent).toContain('ws://10.0.0.2:49134/alice')
  expect(document.body.textContent).not.toContain('s3cret')
  expect(question()?.textContent).toContain('Continue only if you trust it.')
  expect(register).not.toHaveBeenCalled()
  await press('Cancel')
  expect(getSwitchState().phase).toBe('idle')
  expect(register).not.toHaveBeenCalled()
})

it('stays open for the address it became, and asks about that one', async () => {
  upsertSavedEngine({ ...engine, url: 'ws://10.0.0.9:1' })
  await press('Open')
  expect(getSwitchState().phase).toBe('asking')
  expect(question()?.textContent).toContain('ws://10.0.0.9:1')
  expect(register).not.toHaveBeenCalled()
  await press('Open')
  expect(getSwitchState().phase).not.toBe('asking')
  expect(register).toHaveBeenCalled()
})
