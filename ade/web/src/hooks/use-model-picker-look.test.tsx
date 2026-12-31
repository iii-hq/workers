// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeEach, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import { rememberPickerLook } from '@/lib/model-picker-look'
import { subscribeObserved } from '@/lib/observe-events'
import { ModelPickerRow } from '@/pages/Configuration/tabs/ModelPickerRow'
import { ModelPickerLookSync } from './use-model-picker-look'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/observe-events', () => ({ subscribeObserved: vi.fn() }))

const id = 'console-model-picker'
let remote: { value: string | null; metadata: unknown; away: boolean }
const writes = vi.fn()
/** What the engine calls when the entry changed. */
let changed = () => {}
let connected = (_state: string) => {}

const shown = () =>
  document.querySelector<HTMLInputElement>('input[type="radio"]:checked')?.value
const settle = () =>
  act(async () => {
    await new Promise((done) => setTimeout(done, 0))
  })

async function open() {
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  await act(async () =>
    root.render(
      <>
        <ModelPickerLookSync />
        <ul>
          <ModelPickerRow />
        </ul>
      </>,
    ),
  )
  await settle()
  return async () => {
    await act(async () => root.unmount())
    host.remove()
  }
}

beforeEach(() => {
  vi.clearAllMocks()
  localStorage.clear()
  rememberPickerLook(null, { saved: true })
  remote = {
    value: null,
    metadata: { iii_console: 'part' },
    away: false,
  }
  vi.mocked(subscribeObserved).mockImplementation(async (_, __, onEvent) => {
    changed = () => onEvent({} as never)
    return () => {}
  })
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener: (listener: (state: string) => void) => {
      connected = listener
      return () => {}
    },
    call: async (fn: string, payload: { value: string }) => {
      if (remote.away) throw new Error('offline')
      if (fn === 'configuration::schema')
        return { id, metadata: remote.metadata }
      if (fn === 'configuration::get') return { id, value: remote.value }
      if (fn !== 'configuration::set') throw new Error(fn)
      writes(payload)
      const old_value = remote.value
      remote.value = payload.value
      return { old_value, new_value: payload.value }
    },
  } as never)
})

it('starts with Classic, and keeps the one that is chosen on the engine', async () => {
  const close = await open()
  expect(shown()).toBe('classic')
  await act(async () =>
    document.querySelector<HTMLElement>('input[value="t3"]')?.click(),
  )
  expect(shown()).toBe('t3')
  await settle()
  expect(writes).toHaveBeenCalledWith(
    expect.objectContaining({ id, value: 'ade:t3' }),
  )
  await close()
})

it('follows a choice made in another browser', async () => {
  const close = await open()
  remote.value = 'ade:t3'
  act(() => changed())
  await settle()
  expect(shown()).toBe('t3')
  await close()
})

it('keeps what was chosen while the engine is away, says so, and gives it over later', async () => {
  remote.value = 'ade:iii'
  const close = await open()
  remote.away = true
  await act(async () =>
    document.querySelector<HTMLElement>('input[value="t3"]')?.click(),
  )
  await settle()
  expect(shown()).toBe('t3')
  expect(document.querySelector('[role="alert"]')?.textContent).toContain(
    'Couldn’t save it on the engine',
  )
  // Also over a reload, and over what the engine had before.
  await close()
  const again = await open()
  expect(shown()).toBe('t3')
  remote.away = false
  act(() => connected('connected'))
  await settle()
  expect(shown()).toBe('t3')
  expect(remote.value).toBe('ade:t3')
  await again()
})

it('goes back to the default with the engine, and doesn’t write its old choice again', async () => {
  rememberPickerLook('t3', { saved: true })
  const close = await open()
  expect(shown()).toBe('classic')
  expect(writes).not.toHaveBeenCalled()
  await close()
})

it('leaves the entry of a worker that has the same name alone', async () => {
  remote.metadata = null
  remote.value = 'ade:t3'
  const close = await open()
  expect(shown()).toBe('classic')
  await act(async () =>
    document.querySelector<HTMLElement>('input[value="t3"]')?.click(),
  )
  await settle()
  expect(writes).not.toHaveBeenCalled()
  await close()
})

it.each(['my-looks/t3', 'ade:unknown'])(
  'draws its own look for "%s", and leaves that choice alone',
  async (value) => {
    rememberPickerLook('t3', { saved: true })
    remote.value = value
    const close = await open()
    expect(shown()).toBe('classic')
    expect(remote.value).toBe(value)
    await close()
    // Nor out of what this browser kept.
    localStorage.setItem('iii-model-picker-look', value)
    window.dispatchEvent(new StorageEvent('storage', { key: null }))
    remote.away = true
    const again = await open()
    expect(shown()).toBe('classic')
    await again()
  },
)
