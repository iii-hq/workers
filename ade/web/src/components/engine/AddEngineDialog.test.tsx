// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  checkEngine,
  type EngineCheck,
  switchEngine,
} from '@/lib/engine-switch'
import {
  loadSavedEngines,
  pinRawStores,
  removeSavedEngine,
  upsertSavedEngine,
} from '@/lib/engines'
import { AddEngineDialog } from './AddEngineDialog'

vi.mock('@/lib/engine-switch', async (original) => ({
  ...(await original<typeof import('@/lib/engine-switch')>()),
  checkEngine: vi.fn(),
  switchEngine: vi.fn(),
}))

let host: HTMLDivElement
let root: Root
const onOpenChange = vi.fn()
const onSwitch = vi.fn()
let answer: EngineCheck

const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 5))
  })
const field = (label: string) => {
  const id = [...document.querySelectorAll('label')].find(
    (l) => l.textContent === label,
  )?.htmlFor
  return document.getElementById(id ?? '') as HTMLInputElement
}
async function type(label: string, value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(field(label), value)
    field(label).dispatchEvent(new Event('input', { bubbles: true }))
  })
}
async function press(name: string) {
  const button = [...document.querySelectorAll('button')].find(
    (b) => b.textContent?.trim() === name,
  )
  if (!button) throw new Error(`no button ${name}`)
  await act(async () => button.click())
  await settle()
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  sessionStorage.clear()
  pinRawStores(localStorage, sessionStorage)
  answer = { ok: true, workers: 1 }
  vi.mocked(checkEngine)
    .mockReset()
    .mockImplementation(async () => answer)
  vi.mocked(switchEngine).mockReset()
  onOpenChange.mockReset()
  onSwitch.mockReset()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  act(() =>
    root.render(
      <AddEngineDialog open onOpenChange={onOpenChange} onSwitch={onSwitch} />,
    ),
  )
  await settle()
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

it('adds an engine that answers, and stays here', async () => {
  answer = { ok: true, workers: 3, namespace: 'acme' }
  await type('Address', '10.0.0.2')
  await type('Name', 'Studio')
  await press('Add')
  expect(loadSavedEngines()).toMatchObject([
    {
      name: 'Studio',
      url: 'ws://10.0.0.2:49134',
      namespace: 'acme',
    },
  ])
  expect(onOpenChange).toHaveBeenCalledWith(false)
  expect(switchEngine).not.toHaveBeenCalled()
  expect(onSwitch).not.toHaveBeenCalled()
})

it('shows the shared name when adding and opening an engine without a local name', async () => {
  answer = { ok: true, workers: 1, name: 'Workshop' }
  await type('Address', '10.0.0.2')
  await press('Add and open')
  expect(checkEngine).toHaveBeenCalledWith(expect.anything(), undefined, {
    withName: true,
  })
  expect(switchEngine).toHaveBeenCalledWith(
    expect.objectContaining({ name: 'Workshop', given: true }),
  )
  expect(loadSavedEngines()[0].given).toBe('Workshop')
})

it('adds and opens when asked to', async () => {
  await type('Address', '10.0.0.2')
  await press('Add and open')
  expect(onSwitch).toHaveBeenCalled()
  expect(switchEngine).toHaveBeenCalledWith(
    expect.objectContaining({ id: loadSavedEngines()[0].id }),
  )
})

it('says why one doesn\u2019t answer, and adds it all the same if asked', async () => {
  answer = { ok: false, reason: 'unreachable', message: 'Nobody there.' }
  await type('Address', '10.0.0.2')
  await press('Add')
  expect(document.querySelector('[role="alert"]')?.textContent).toContain(
    'Nobody there.',
  )
  expect(loadSavedEngines()).toEqual([])
  await press('Add anyway')
  expect(loadSavedEngines()).toHaveLength(1)
  expect(switchEngine).not.toHaveBeenCalled()
})

it('moves a token out of a pasted address into its own field', async () => {
  const paste = new Event('paste', { bubbles: true, cancelable: true })
  Object.assign(paste, {
    clipboardData: { getData: () => 'wss://studio.example.com/?token=s3cret' },
  })
  await act(async () => void field('Address').dispatchEvent(paste))
  expect(field('Address').value).toBe('wss://studio.example.com')
  expect(field('Access token').value).toBe('s3cret')
  expect(field('Access token').type).toBe('password')
  // A second paste over the first: its own token, never the one before.
  field('Address').setSelectionRange(0, field('Address').value.length)
  const again = new Event('paste', { bubbles: true, cancelable: true })
  Object.assign(again, {
    clipboardData: { getData: () => 'wss://other.example.com/?token=second' },
  })
  await act(async () => void field('Address').dispatchEvent(again))
  expect(field('Address').value).toBe('wss://other.example.com')
  expect(field('Access token').value).toBe('second')
  // Another server typed over it: the token was not for that one.
  await type('Address', 'ws://10.0.0.2:1')
  expect(field('Access token').value).toBe('')
  // Typed instead of pasted, it is moved when the engine is added.
  await type('Address', 'ws://10.0.0.2:1?token=typed')
  await press('Add')
  expect(loadSavedEngines()).toMatchObject([
    { url: 'ws://10.0.0.2:1', token: 'typed' },
  ])
})

it('offers the engine that is there already, in whatever way it is written', async () => {
  upsertSavedEngine({
    id: 'studio',
    name: 'Studio',
    url: 'ws://10.0.0.2:49134',
    off: true,
    addedAt: 1,
  })
  await type('Address', 'http://10.0.0.2:49134/')
  await press('Add')
  expect(document.querySelector('[role="alert"]')?.textContent).toContain(
    'You have this one: Studio, switched off.',
  )
  expect(checkEngine).not.toHaveBeenCalled()
  await press('Switch on and open')
  expect(loadSavedEngines()).toHaveLength(1)
  expect(loadSavedEngines()[0].off).toBeFalsy()
  expect(switchEngine).toHaveBeenCalledWith(
    expect.objectContaining({ id: 'studio' }),
  )
})

it('keeps a token that was typed before the address', async () => {
  await type('Access token', 'early')
  await type('Address', '1')
  await type('Address', '10.0.0.2')
  await press('Add')
  expect(loadSavedEngines()).toMatchObject([
    { url: 'ws://10.0.0.2:49134', token: 'early' },
  ])
})

it('offers the new token for an engine that is there, and keeps the old one otherwise', async () => {
  upsertSavedEngine({
    id: 'studio',
    name: 'Studio',
    url: 'ws://10.0.0.2:49134',
    token: 'old',
    addedAt: 1,
  })
  await type('Address', '10.0.0.2')
  await type('Access token', 'fresh')
  await press('Add')
  expect(document.querySelector('[role="alert"]')?.textContent).toContain(
    'another access token',
  )
  expect(loadSavedEngines()[0].token).toBe('old')
  await press('Use this token')
  expect(loadSavedEngines()).toMatchObject([{ id: 'studio', token: 'fresh' }])
  expect(onOpenChange).toHaveBeenCalledWith(false)
})

it('takes a token typed first to one server only', async () => {
  answer = { ok: false, reason: 'unreachable', message: 'Nobody there.' }
  await type('Access token', 'early')
  await type('Address', '10.0.0.2')
  await press('Add')
  await type('Address', '10.0.0.9')
  expect(field('Access token').value).toBe('')
})

it('keeps the earlier token when the engine does not take the new one', async () => {
  const saved = {
    id: 'studio',
    name: 'Studio',
    url: 'ws://10.0.0.2:49134',
    token: 'old',
    addedAt: 1,
  }
  upsertSavedEngine(saved)
  await type('Address', '10.0.0.2')
  await type('Access token', 'wrong')
  await press('Add')
  answer = { ok: false, reason: 'closed', message: 'It closed.' }
  await press('Use this token')
  expect(document.querySelector('[role="alert"]')?.textContent).toContain(
    'Studio keeps its earlier token. It closed.',
  )
  expect(loadSavedEngines()).toEqual([saved])
  // Removed in another tab during the check: it doesn't come back.
  await press('Add')
  answer = { ok: true, workers: 1 }
  vi.mocked(checkEngine).mockImplementationOnce(async () => {
    removeSavedEngine('studio')
    return answer
  })
  await press('Use this token')
  expect(loadSavedEngines()).toEqual([])
  expect(document.body.textContent).toContain('changed in another tab')
})
