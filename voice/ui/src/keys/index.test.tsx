import type { Host } from '@iii-dev/console-ui'
import { afterEach, expect, it, vi } from 'vitest'
import type { AsSaid } from '../lib/as-said'
import type { DictationController, DictationStatus } from '../lib/dictation'
import { installDictationKeys } from './index'

vi.mock('react', async (original) => ({
  ...await original<typeof import('react')>(),
  useEffect: vi.fn(),
  useState: vi.fn(),
  useSyncExternalStore: vi.fn(),
}))
vi.mock('react-dom/client', () => ({ createRoot: () => ({ render() {}, unmount() {} }) }))
vi.mock('@iii-dev/console-ui', () => ({ IconButton: 'button' }))
vi.mock('../lib/capture', () => ({
  startCapture: vi.fn(),
  micUnavailableReason: () => null,
  MIC_DENIED: 'microphone access was denied',
  MIC_INSECURE: 'the microphone needs a secure (https) page',
}))
vi.mock('../lib/client', () => ({
  doctor: vi.fn(async () => ({})),
  dictationStart: vi.fn(),
  dictationStop: vi.fn(),
}))
vi.mock('../lib/playback', () => ({ useBrowserPlayback: vi.fn() }))
vi.mock('../lib/voice-chat', () => ({ subscribeAutoReplies: vi.fn() }))

let keys: ReturnType<typeof installDictationKeys> | undefined

afterEach(() => {
  keys?.dispose()
  vi.unstubAllGlobals()
})

async function pressEscape() {
  const event = Object.assign(new Event('keydown', { cancelable: true, bubbles: true }), { key: 'Escape', code: 'Escape' })
  window.dispatchEvent(event)
  document.dispatchEvent(event)
  await new Promise((resolve) => setTimeout(resolve, 1))
  return event
}

it('Escape cancels listening but reaches the agent while dictation is stopping', async () => {
  // Separate targets let us drive window capture and document bubbling in order.
  vi.stubGlobal('window', Object.assign(new EventTarget(), { setTimeout, clearTimeout }))
  vi.stubGlobal('HTMLElement', class {})
  vi.stubGlobal('document', Object.assign(new EventTarget(), {
    activeElement: null,
    querySelector: () => null,
    createElement: () => ({ dataset: {}, setAttribute() {}, remove() {} }),
    body: { appendChild() {} },
  }))
  const host = { iii: {
    on: () => () => {},
    observe: () => () => {},
    browserId: 'b',
    call: vi.fn(async () => ({})),
  } }
  let status: DictationStatus = 'idle'
  const controller = {
    getState: () => ({ status }),
    subscribe: () => () => {},
    lastSaid: () => null,
    getAnalyser: () => null,
    cancel: vi.fn(),
  }
  const asSaid = { begin() {}, end() {} }
  keys = installDictationKeys(host as unknown as Host, controller as unknown as DictationController, asSaid as unknown as AsSaid)

  status = 'listening'
  const listening = await pressEscape()
  expect(controller.cancel).toHaveBeenCalledOnce()
  expect(listening.defaultPrevented).toBe(true)

  controller.cancel.mockClear()
  status = 'stopping'
  const stopping = await pressEscape()
  expect(controller.cancel).not.toHaveBeenCalled()
  expect(stopping.defaultPrevented).toBe(false)
})
