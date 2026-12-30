import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { FunctionCallMessage, Message } from '@/types/chat'
import { loadExportRedactor } from './export-redaction'
import {
  registerExtObserverActivityRenderer,
  registerExtRenderer,
  setUiAssetsStatus,
  setUiLoadFailed,
  setWorkerPagesOff,
  trackUiLoad,
} from './ui-slots'

const cleanups: Array<() => void> = []
const hide = (value: unknown) =>
  JSON.parse(JSON.stringify(value).replaceAll('rt_secret', '[hidden]'))
const register = (redactRaw: (value: unknown) => unknown) => {
  cleanups.push(
    registerExtRenderer({
      renderer: {
        id: 'runner',
        isMatch: (id) => id === 'runner::exec',
        tryRender: () => null,
        redactRaw,
      },
      scope: 'runner',
      path: 'runner/ui.js',
    }),
    registerExtObserverActivityRenderer({
      renderer: {
        id: 'runner',
        isMatch: (id) => id === 'runner::on-exit',
        tryRender: () => null,
        redactRaw,
      },
      scope: 'runner',
      path: 'runner/ui.js',
    }),
  )
}

const call = (functionId: string): Message => ({
  id: functionId,
  role: 'function-call',
  functionId,
  input: { runtime_id: 'rt_secret' },
  output: { ok: 'rt_secret' },
  createdAt: 1,
})

beforeEach(() => {
  setUiAssetsStatus('ready')
})
afterEach(() => {
  for (const cleanup of cleanups.splice(0)) cleanup()
  setUiAssetsStatus('unavailable')
  vi.useRealTimers()
  vi.restoreAllMocks()
})

describe('loadExportRedactor', () => {
  it('hides what the worker hides, in its own calls only', async () => {
    register(hide)
    const redact = await loadExportRedactor()
    const [own, other] = redact([call('runner::exec'), call('other::exec')])
    expect(JSON.stringify(own)).not.toContain('rt_secret')
    expect(JSON.stringify(own)).toContain('[hidden]')
    expect(other).toEqual(call('other::exec'))
  })

  it('withholds the values when the worker cannot hide them', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {})
    register(() => {
      throw new Error('broken')
    })
    const redact = await loadExportRedactor()
    expect(JSON.stringify(redact([call('runner::exec')]))).not.toContain(
      'rt_secret',
    )
  })

  it('hides an observed event in the notification that brought it', async () => {
    register(hide)
    const redact = await loadExportRedactor()
    const [notification] = redact([
      {
        id: 'n',
        role: 'user',
        notification: true,
        observerId: 'sub_1',
        content: '[notification] exit: {"runtime_id":"rt_secret"}',
        createdAt: 1,
      },
      {
        id: 'f',
        role: 'system',
        kind: 'observer-fired',
        content: 'exit',
        observer: {
          observer_id: 'sub_1',
          function_id: 'runner::on-exit',
          target: 'harness::send',
          once: true,
          retired: true,
          fired_at: 1,
        },
        createdAt: 1,
      },
    ])
    expect(notification).toMatchObject({
      content: '[notification] exit: {"runtime_id":"[hidden]"}',
    })
  })

  it('hides it in the call that observes the function', async () => {
    register(hide)
    const redact = await loadExportRedactor()
    const observe = (functionId: string): Message => ({
      ...(call('harness::observe') as FunctionCallMessage),
      input: { function_id: functionId, args: { runtime_id: 'rt_secret' } },
    })
    const [own, other] = redact([
      observe('runner::on-exit'),
      observe('other::on-exit'),
    ])
    expect(JSON.stringify(own)).not.toContain('rt_secret')
    expect(other).toEqual(observe('other::on-exit'))
  })

  it('stops while worker pages are off', async () => {
    setWorkerPagesOff(true)
    await expect(loadExportRedactor()).rejects.toThrow('Trust this engine')
    setWorkerPagesOff(false)
    await expect(loadExportRedactor()).resolves.toBeTypeOf('function')
  })

  it('waits for a page that arrives after the first ones', async () => {
    let arrive!: () => void
    trackUiLoad(
      new Promise((resolve) => {
        arrive = resolve
      }),
    )
    const loading = loadExportRedactor()
    register(hide)
    arrive()
    const redact = await loading
    expect(JSON.stringify(redact([call('runner::exec')]))).not.toContain(
      'rt_secret',
    )
  })

  it('stops when a worker’s page did not load: it may hide something', async () => {
    setUiLoadFailed('runner/ui.js', true)
    await expect(loadExportRedactor()).rejects.toThrow('runner/ui.js')
    setUiLoadFailed('runner/ui.js', false)
    await expect(loadExportRedactor()).resolves.toBeTypeOf('function')
  })

  it('waits for the workers’ UI, which knows what to hide', async () => {
    setUiAssetsStatus('loading')
    const loading = loadExportRedactor()
    register(hide)
    setUiAssetsStatus('ready')
    const redact = await loading
    expect(JSON.stringify(redact([call('runner::exec')]))).not.toContain(
      'rt_secret',
    )
  })

  it('gives up rather than export what a worker would hide', async () => {
    vi.useFakeTimers()
    setUiAssetsStatus('loading')
    const loading = expect(loadExportRedactor()).rejects.toThrow(
      'Worker pages are still loading',
    )
    await vi.advanceTimersByTimeAsync(15_000)
    await loading
  })
})
