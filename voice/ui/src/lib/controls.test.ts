import { Children, isValidElement, type ReactNode, type ReactElement } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Host, SessionTurnSummaryProps } from '@iii-dev/console-ui'
import { DictationController } from './dictation'
import { startCapture, type CaptureHandle } from './capture'
import { MicButton, useMicPointer } from './mic'
import { useBarTail } from './bar-tail'
import type { DictationStatus } from './dictation'
import { createVoiceTurnSummary } from '../turn-summary'
import { doctor } from './client'
import type { DoctorResponse } from './types'
import { useSettingsChanged } from './settings-events'
import { subscribeAutoReplies } from './voice-chat'

// Small deterministic hook host: real control code and controller, no DOM or
// new browser-test dependencies. Browser capture/transport remain simulated.
const hooks = vi.hoisted(() => ({ cursor: 0, values: [] as any[], effects: [] as Array<() => void>, cleanups: [] as Array<() => void> }))
const playback = vi.hoisted(() => ({ state: { phase: 'idle' } as any, play: vi.fn(), enqueue: vi.fn(), stop: vi.fn() }))
vi.mock('react', async (original) => {
  const react = await original<typeof import('react')>()
  return { ...react,
    useId: () => 'voice-test',
    useMemo: (fn: () => unknown) => fn(),
    useState(initial: any) {
      const i = hooks.cursor++
      if (!(i in hooks.values)) hooks.values[i] = typeof initial === 'function' ? initial() : initial
      return [hooks.values[i], (value: any) => { hooks.values[i] = typeof value === 'function' ? value(hooks.values[i]) : value }]
    },
    useRef(initial: any) {
      const i = hooks.cursor++
      return hooks.values[i] ?? (hooks.values[i] = { current: initial })
    },
    useCallback(fn: any, deps: unknown[]) {
      const i = hooks.cursor++
      const previous = hooks.values[i]
      if (!previous || deps.some((value, j) => !Object.is(value, previous.deps[j]))) {
        hooks.values[i] = { fn, deps }
      }
      return hooks.values[i].fn
    },
    useSyncExternalStore(_subscribe: any, snapshot: any) { return snapshot() },
    useEffect(effect: () => any, deps: unknown[]) {
      const i = hooks.cursor++
      const previous = hooks.values[i]
      if (!previous || deps.some((value, j) => !Object.is(value, previous[j]))) {
        hooks.values[i] = deps
        hooks.effects.push(() => { hooks.cleanups[i]?.(); hooks.cleanups[i] = effect() })
      }
    },
  }
})
vi.mock('@iii-dev/console-ui', () => ({
  IconButton: 'button', PageShell: 'main', PageHeader: 'header', PageBody: 'div', PageMain: 'div',
  PageSidebar: 'aside', WorkerConfigurationDialog: 'dialog', StatusDot: 'span', StatusPanel: 'div',
}))
vi.mock('./choices', async (original) => ({
  ...await original<typeof import('./choices')>(),
  useChoices: () => ({ choices: null, refresh: vi.fn() }),
}))
vi.mock('./progress', () => ({ useModelProgress: () => ({}) }))
vi.mock('./capture', () => ({
  startCapture: vi.fn(),
  micUnavailableReason: () => null,
  MIC_DENIED: 'microphone access was denied',
  MIC_INSECURE: 'the microphone needs a secure (https) page',
}))
vi.mock('./client', async (original) => ({
  ...await original<typeof import('./client')>(),
  doctor: vi.fn(async () => ({
    chat_controls: true,
    speech_version: 3,
    tts: { backend: 'piper', available: true, playing: 0, presets: { languages: 1, available: true, max_attempts: 2 } },
  })),
  dictationStart: (iii: any, req: any) => iii.call('voice::dictation::start', req),
  dictationStop: (iii: any, req: any) => iii.call('voice::dictation::stop', req),
}))
vi.mock('./settings-events', () => ({ useSettingsChanged: vi.fn() }))
vi.mock('./playback', () => ({ useBrowserPlayback: () => playback }))
vi.mock('./voice-chat', () => ({
  fetchSpokenReply: vi.fn(async () => ({ id: 'reply', text: 'Hello.' })),
  selectedChatText: vi.fn(() => ''), subscribeAutoReplies: vi.fn(() => () => {}),
}))
function render<T>(fn: () => T): T {
  hooks.cursor = 0
  const output = fn()
  for (const effect of hooks.effects.splice(0)) effect()
  return output
}
function all(node: ReactNode): ReturnType<typeof Children.toArray> {
  return Children.toArray(node).flatMap((child) => isValidElement<{ children?: ReactNode }>(child)
    ? [child, ...all(child.props.children)] : [child])
}
function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((yes) => { resolve = yes })
  return { promise, resolve }
}
beforeEach(() => {
  vi.clearAllMocks()
  hooks.cursor = 0; hooks.values = []; hooks.effects = []; hooks.cleanups = []
  vi.stubGlobal('window', globalThis)
  vi.stubGlobal('document', { addEventListener: vi.fn(), removeEventListener: vi.fn() })
  playback.state = { phase: 'idle' }
  playback.play.mockImplementation(async (synthesize) => {
    try { await synthesize(); playback.state = { phase: 'speaking' } }
    catch (error) { playback.state = { phase: 'error', message: (error as Error).message } }
  })
})
afterEach(() => {
  for (const cleanup of hooks.cleanups) cleanup?.()
  vi.useRealTimers(); vi.unstubAllGlobals()
})

describe('slow taps on the mic', () => {
  const setup = () => {
    vi.useFakeTimers()
    vi.mocked(startCapture).mockResolvedValue({ stop: vi.fn(async () => {}) })
    const remoteStop = vi.fn(async () => ({ text: '' }))
    const iii = { on: () => () => {}, browserId: 'browser', call: (id: string) => id.endsWith('::start')
      ? Promise.resolve({ session_id: 'session' }) : remoteStop() }
    const controller = new DictationController({ iii } as unknown as Host)
    const control = () => MicButton({ pointer: useMicPointer(controller, vi.fn()), className: 'mic' })
    return { controller, control, remoteStop }
  }

  it('a slow tap that starts dictation leaves it listening', async () => {
    const { controller, control, remoteStop } = setup()
    render(control).props.onPointerDown()
    await vi.advanceTimersByTimeAsync(400 + 200)
    render(control).props.onPointerUp()
    await vi.advanceTimersByTimeAsync(0)
    expect(remoteStop).not.toHaveBeenCalled()
    expect(controller.getState().status).toBe('listening')
  })

  it('a long press on a running dictation still stops it', async () => {
    const { controller, control, remoteStop } = setup()
    const first = render(control)
    first.props.onPointerDown()
    first.props.onPointerUp()
    await vi.advanceTimersByTimeAsync(0)
    expect(controller.getState().status).toBe('listening')
    render(control).props.onPointerDown()
    await vi.advanceTimersByTimeAsync(400 + 200)
    render(control).props.onPointerUp()
    await vi.advanceTimersByTimeAsync(0)
    expect(remoteStop).toHaveBeenCalledOnce()
  })
})

describe('recording bar tail', () => {
  const kept = () => false

  it('outlives a kept dictation by 600 ms, from the very render that reads idle', async () => {
    vi.useFakeTimers()
    let status: DictationStatus = 'listening'
    const view = () => useBarTail(status, kept)
    expect(render(view).tail).toBe(false)
    status = 'stopping'
    expect(render(view).tail).toBe(false)
    status = 'idle'
    expect(render(view).tail).toBe(true)
    expect(render(view).tail).toBe(true)
    await vi.advanceTimersByTimeAsync(600)
    expect(render(view).tail).toBe(false)
  })

  it('keeps the bar when Stop failed but the committed text was delivered', () => {
    let status: DictationStatus = 'stopping'
    const view = () => useBarTail(status, kept)
    render(view)
    status = 'error'
    expect(render(view).tail).toBe(true)
  })

  it('gives a dictation discarded by any path no tail', () => {
    let status: DictationStatus = 'stopping'
    const view = () => useBarTail(status, () => true)
    render(view)
    status = 'idle'
    expect(render(view).tail).toBe(false)
  })

  it('counts dictations, so one started during a tail gets a fresh bar', () => {
    let status: DictationStatus = 'idle'
    const view = () => useBarTail(status, kept)
    const first = render(view).run
    status = 'starting'
    const second = render(view).run
    status = 'listening'
    expect(render(view).run).toBe(second)
    expect(second).toBe(first + 1)
  })
})

describe('microphone button gestures with unresolved permission', () => {
  it.each(['click', 'hold-release', 'hold-cancel'])('%s stops without waiting for permission', async (gesture) => {
    vi.useFakeTimers()
    const mic = deferred<CaptureHandle>()
    const requested = deferred<void>()
    vi.mocked(startCapture).mockImplementationOnce(() => { requested.resolve(); return mic.promise })
    const remoteStop = vi.fn(async () => ({ text: '' }))
    const iii = { on: () => () => {}, browserId: 'browser', call: (id: string) => id.endsWith('::start')
      ? Promise.resolve({ session_id: 'session' }) : remoteStop() }
    const controller = new DictationController({ iii } as unknown as Host)
    const finish = vi.fn()
    const control = () => MicButton({ pointer: useMicPointer(controller, finish), className: 'mic' })
    const initial = render(control)
    initial.props.onPointerDown()
    if (gesture === 'click') initial.props.onPointerUp()
    else await vi.advanceTimersByTimeAsync(400)
    // Push-to-talk needs a real hold; a release sooner is a slow tap that keeps listening.
    if (gesture === 'hold-release') await vi.advanceTimersByTimeAsync(600)
    await requested.promise
    const opening = render(control)
    expect(opening.props['aria-pressed']).toBe(true)
    if (gesture === 'hold-cancel') opening.props.onPointerCancel()
    else {
      if (gesture === 'click') opening.props.onPointerDown()
      opening.props.onPointerUp()
    }
    await vi.advanceTimersByTimeAsync(0)
    expect(remoteStop).toHaveBeenCalledOnce()
    expect(controller.getState().status).toBe('idle')
    expect(render(control).props['aria-pressed']).toBe(false)
    const close = vi.fn(async () => {})
    mic.resolve({ stop: close })
    await vi.advanceTimersByTimeAsync(0)
    expect(close).toHaveBeenCalledOnce()
  })
})

describe('chat read-aloud controls use current availability on every attempt', () => {
  it('follows settings events without a timer and flags failed observer setup', async () => {
    const { useSettingsChanged: realHook } = await vi.importActual<typeof import('./settings-events')>('./settings-events')
    const reload = vi.fn()
    const timer = vi.fn()
    const on = vi.fn((_id: string, _fn: () => void) => vi.fn())
    const observe = vi.fn(() => vi.fn())
    vi.stubGlobal('window', { addEventListener: vi.fn(), removeEventListener: vi.fn(), setInterval: timer })
    const host = { iii: { on, observe, browserId: 'tab', addConnectionStateListener: () => () => {} } } as unknown as Host
    expect(render(() => realHook(host, reload))).toBe(false)
    expect(timer).not.toHaveBeenCalled()
    expect(reload).not.toHaveBeenCalled()
    expect(observe).toHaveBeenCalledWith('voice::on-settings-changed', on.mock.calls[0][0] + '::tab')
    on.mock.calls[0][1]()
    expect(reload).toHaveBeenCalledOnce()
    expect(observe).toHaveBeenCalledWith('voice::on-choice', on.mock.calls[1][0] + '::tab')
    const onChoice = on.mock.calls[1][1] as (event: object) => void
    onChoice({ for: 'reading', state: 'getting', received_bytes: 1 })
    expect(reload).toHaveBeenCalledOnce()
    onChoice({ for: 'reading', state: 'chosen' })
    expect(reload).toHaveBeenLastCalledWith({ for: 'reading', state: 'chosen' })
    observe.mockImplementationOnce(() => { throw new Error('offline') })
    const offline = { ...host }
    render(() => realHook(offline, reload))
    expect(render(() => realHook(offline, reload))).toBe(true)
  })

  it('recovers missed events on visible interaction while reading is blocked', async () => {
    const { useSettingsChanged: realHook } = await vi.importActual<typeof import('./settings-events')>('./settings-events')
    const reload = vi.fn()
    const events = new EventTarget()
    const page = Object.assign(events, { visibilityState: 'visible' })
    vi.stubGlobal('window', new EventTarget())
    vi.stubGlobal('document', page)
    const off = () => () => {}
    const host = { iii: { on: off, observe: off, addConnectionStateListener: off } } as unknown as Host
    vi.useFakeTimers()
    render(() => realHook(host, reload, true, true))
    page.dispatchEvent(new Event('pointerdown'))
    page.dispatchEvent(new Event('keydown'))
    expect(reload).toHaveBeenCalledOnce()
    vi.advanceTimersByTime(30_000)
    expect(reload).toHaveBeenCalledOnce()
    page.visibilityState = 'hidden'
    page.dispatchEvent(new Event('keydown'))
    expect(reload).toHaveBeenCalledOnce()
    page.visibilityState = 'visible'
    page.dispatchEvent(new Event('keydown'))
    expect(reload).toHaveBeenCalledTimes(2)
    render(() => realHook(host, reload, true, false))
    vi.advanceTimersByTime(30_000)
    page.dispatchEvent(new Event('pointerdown'))
    window.dispatchEvent(new Event('focus'))
    expect(reload).toHaveBeenCalledTimes(2)
  })

  it('keeps Refresh clickable during a blocked reading recheck', async () => {
    const { VoicePage } = await import('../page')
    const { useSettingsChanged: realHook } = await vi.importActual<typeof import('./settings-events')>('./settings-events')
    vi.mocked(useSettingsChanged).mockImplementation(realHook)
    const page = Object.assign(new EventTarget(), { visibilityState: 'visible' })
    vi.stubGlobal('window', new EventTarget())
    vi.stubGlobal('document', page)
    const off = () => () => {}
    const host = {
      iii: { on: off, observe: off, addConnectionStateListener: off, call: vi.fn(async () => ({ sessions: [], models: [] })) },
      uiClasses: {},
    } as unknown as Host
    const controller = { getState: () => ({ status: 'idle' }) } as unknown as DictationController
    const button = () => {
      const shell = render(() => VoicePage({ host, controller } as Parameters<typeof VoicePage>[0]))
      const header = Children.toArray(shell.props.children)[0] as ReactElement<{ actions: ReactElement<any> }>
      return header.props.actions.props
    }
    const blocked = { tts: { backend: 'off', available: false } } as DoctorResponse
    try {
      vi.mocked(doctor).mockResolvedValueOnce(blocked).mockResolvedValueOnce(blocked)
      button()
      await vi.waitFor(() => expect(host.iii.call).toHaveBeenCalledWith('voice::models::list', {}))
      expect(button().disabled).toBe(false)
      const pending = deferred<DoctorResponse>()
      vi.mocked(doctor).mockReturnValueOnce(pending.promise)
      page.dispatchEvent(new Event('pointerdown'))
      expect(doctor).toHaveBeenCalledTimes(3)
      const refresh = button()
      expect(refresh.disabled).toBe(false)
      refresh.onClick()
      expect(doctor).toHaveBeenCalledTimes(4)
      expect(button().disabled).toBe(true)
      pending.resolve(blocked)
    } finally {
      vi.mocked(useSettingsChanged).mockReset()
    }
  })

  it('does not observe settings or poll for a hidden chat row', async () => {
    const { useSettingsChanged: realHook } = await vi.importActual<typeof import('./settings-events')>('./settings-events')
    vi.mocked(useSettingsChanged).mockImplementation(realHook)
    const on = vi.fn(() => () => {})
    const timer = vi.fn()
    vi.stubGlobal('window', {
      addEventListener: vi.fn(), removeEventListener: vi.fn(), setInterval: timer, clearInterval: vi.fn(),
    })
    const listen = vi.fn((_handler: (state: string) => void) => () => {})
    const host = { iii: { on, observe: vi.fn(() => () => {}), addConnectionStateListener: listen } } as unknown as Host
    const component = createVoiceTurnSummary(host).render as (props: SessionTurnSummaryProps) => ReactNode
    vi.mocked(doctor).mockResolvedValueOnce({ chat_controls: false, tts: { backend: 'host' } } as DoctorResponse)
    const view = () => render(() => component({ sessionId: 'chat', isStreaming: true } as SessionTurnSummaryProps))
    try {
      view(); await Promise.resolve(); await Promise.resolve()
      expect(view()).toBeNull()
      expect(doctor).toHaveBeenCalledOnce()
      expect(on).not.toHaveBeenCalled()
      expect(timer).not.toHaveBeenCalled()
      listen.mock.calls.at(-1)![0]('connected')
      await Promise.resolve(); await Promise.resolve()
      expect(view()).not.toBeNull()
      expect(on).toHaveBeenCalledTimes(2)
    } finally {
      vi.mocked(useSettingsChanged).mockReset()
    }
  })

  it('turns off automatic reading before a local session can start using a provider', async () => {
    vi.mocked(doctor).mockResolvedValueOnce({
      chat_controls: true, speech_version: 2, tts: { backend: 'host', available: true, playing: 0 },
    } as DoctorResponse)
    const call = vi.fn()
    const registration = createVoiceTurnSummary({ iii: { call } } as unknown as Host)
    const component = registration.render as (props: SessionTurnSummaryProps) => ReactNode
    const view = () => render(() => component({ sessionId: 'chat', isStreaming: true } as SessionTurnSummaryProps))
    const toggle = () => all(view()).find((node) => isValidElement(node)
      && (node.props as any)['aria-pressed'] !== undefined) as ReactElement<any>
    view(); await Promise.resolve(); await Promise.resolve()
    toggle().props.onClick()
    expect(toggle().props['aria-pressed']).toBe(true)
    vi.mocked(useSettingsChanged).mock.calls.at(-1)![1]()
    await Promise.resolve(); await Promise.resolve()
    expect(toggle().props['aria-pressed']).toBe(false)
    expect(playback.stop).toHaveBeenCalled()
    expect(playback.enqueue).not.toHaveBeenCalled()
  })

  const voiceChat = async (first: object) => {
    vi.mocked(doctor).mockResolvedValueOnce(first as DoctorResponse)
    const call = vi.fn()
    const registration = createVoiceTurnSummary({ iii: { call } } as unknown as Host)
    const component = registration.render as (props: SessionTurnSummaryProps) => ReactNode
    const view = () => render(() => component({ sessionId: 'chat', isStreaming: true } as SessionTurnSummaryProps))
    const toggle = () => all(view()).find((node) => isValidElement(node)
      && (node.props as any)['aria-pressed'] !== undefined) as ReactElement<any>
    view(); await Promise.resolve(); await Promise.resolve()
    toggle().props.onClick()
    expect(toggle().props['aria-pressed']).toBe(true)
    const change = async (choice?: object, next = first) => {
      vi.mocked(doctor).mockResolvedValueOnce(next as DoctorResponse)
      vi.mocked(useSettingsChanged).mock.calls.at(-1)![1](choice as any)
      await Promise.resolve(); await Promise.resolve()
    }
    return { view, toggle, change, call }
  }
  const through = (backend: string) => ({ chat_controls: true, speech_version: 2, tts: { backend, available: true, playing: 0 } })

  it.each(['host', 'router'])('keeps queued %s speech on the same route through a speed change', async (backend) => {
    const base = through(backend)
    const tts = backend === 'host' ? base.tts : { ...base.tts, presets: { languages: 1, available: true } }
    const original = { ...base, tts, worker_instance: 'boot', tts_revision: 7 }
    const { call, change, toggle } = await voiceChat(original)
    const stream = vi.mocked(subscribeAutoReplies).mock.calls.at(-1)![2].streaming!
    stream.onChunk('Before.')
    const current = { ...original, speech_version: original.speech_version + 1 }
    await change(undefined, current)
    expect(toggle().props['aria-pressed']).toBe(true)
    expect(subscribeAutoReplies).toHaveBeenCalledOnce()
    stream.onChunk('After.')
    call.mockImplementation(async (_id, req) => {
      if (req.if_speech_version !== undefined && req.if_speech_version !== current.speech_version) {
        throw new Error('Speech settings changed')
      }
      expect(req.if_instance).toBe('boot')
      expect(req.require_provider).toBe(true)
      if (backend === 'host') expect(req.local_only).toBe(true)
      else expect(req.if_tts_revision).toBe(7)
    })
    for (const [synthesize] of playback.enqueue.mock.calls) await synthesize()
    expect(call.mock.calls.map(([, req]) => req.text)).toEqual(['Before.', 'After.'])
  })

  it.each(['router', 'openai'])('discloses the %s provider even when presets are configured', async (backend) => {
    const base = through(backend)
    const { view } = await voiceChat({ ...base, tts: { ...base.tts, presets: { languages: 1, available: true } } })
    expect(all(view())).toContain('Reading sends chat text to a speech provider.')
  })

  it('pins the displayed default and stops when a refresh names another owner', async () => {
    const first = { ...through('router'), worker_instance: 'boot', tts_revision: 1, chat_router_model: 'alpha::one' }
    const { toggle, change, call, view } = await voiceChat(first)
    expect(all(view())).toContain('alpha::one')
    const stream = vi.mocked(subscribeAutoReplies).mock.calls.at(-1)![2].streaming!
    stream.onChunk('One.')
    const [synthesize] = playback.enqueue.mock.calls[0]
    await synthesize()
    expect(call.mock.calls[0][1]).toMatchObject({ if_router_model: 'alpha::one', require_provider: true })
    await change(undefined, { ...first, chat_router_model: 'beta::one' })
    expect(toggle().props['aria-pressed']).toBe(false)
    expect(playback.stop).toHaveBeenCalled()
  })

  it('explains an unresolved default and disables automatic reading only', async () => {
    const first = through('router')
    const { toggle, change, view } = await voiceChat(first)
    const reason = 'Voice chat cannot identify the router provider.'
    await change(undefined, { ...first, chat_problem: reason })
    expect(toggle().props.disabled).toBe(true)
    expect(toggle().props.title).toBe(reason)
    expect(all(view())).toContain(reason)
    await change(undefined, first)
    expect(toggle().props.disabled).toBe(false)
    expect(toggle().props['aria-pressed']).toBe(false)
  })

  it('stops automatic reading when the service changes behind the same router', async () => {
    const first = { ...through('router'), tts_revision: 1 }
    const { toggle, change } = await voiceChat(first)
    await change(undefined, { ...first, tts_revision: 2 })
    expect(toggle().props['aria-pressed']).toBe(false)
    expect(playback.stop).toHaveBeenCalled()
  })

  it('sends no more of a reply once another service may be the one that reads', async () => {
    const { view, toggle, change } = await voiceChat(through('router'))
    const stream = vi.mocked(subscribeAutoReplies).mock.calls.at(-1)![2].streaming!
    await change({ for: 'listening', state: 'chosen', option: 'off' })
    expect(toggle().props['aria-pressed']).toBe(true)
    await change({ for: 'reading', state: 'chosen', option: 'service:other' })
    stream.onChunk('Not for the other service.')
    expect(playback.enqueue).not.toHaveBeenCalled()
    expect(toggle().props['aria-pressed']).toBe(false)
    expect(all(view())).toContain('The voice choice changed. Turn Voice chat on again to go on.')
  })

  it('ends when the settings move reading to another kind of provider', async () => {
    const { toggle, change } = await voiceChat(through('router'))
    await change(undefined, through('openai'))
    expect(toggle().props['aria-pressed']).toBe(false)
  })

  it('goes on when one voice of the engine takes over from another', async () => {
    const { toggle, change, call } = await voiceChat({ ...through('host'), tts_revision: 1 })
    const stream = vi.mocked(subscribeAutoReplies).mock.calls.at(-1)![2].streaming!
    stream.onChunk('Already queued.')
    await change({ for: 'reading', state: 'chosen', option: 'engine:piper' }, { ...through('piper'), tts_revision: 2 })
    expect(toggle().props['aria-pressed']).toBe(true)
    await playback.enqueue.mock.calls[0][0]()
    expect(call.mock.calls[0][1].local_only).toBe(true)
    expect(call.mock.calls[0][1].if_tts_revision).toBeUndefined()
  })

  it('stops chat when a preset changes provider with the same local default', async () => {
    const local = through('piper')
    const first = { ...local, tts_revision: 1, tts: { ...local.tts, presets: { languages: 1, available: true } } }
    const { toggle, change } = await voiceChat(first)
    await change(undefined, { ...first, speech_version: 3, tts_revision: 2 })
    expect(toggle().props['aria-pressed']).toBe(false)
    expect(playback.stop).toHaveBeenCalled()
  })

  it('does not warn about sending text when reading is off', async () => {
    const { view, change } = await voiceChat(through('host'))
    await change(undefined, { tts: { backend: 'off', presets: { languages: 1 } } })
    expect(all(view())).not.toContain('Language presets can send chat text to a speech provider even with a local engine.')
  })

  it('queues prepared streaming prose without replaying the final reply', async () => {
    const call = vi.fn(async () => ({ text: 'Olá.', max_chunk_chars: 600 }))
    const registration = createVoiceTurnSummary({ iii: { call } } as unknown as Host)
    const component = registration.render as (props: SessionTurnSummaryProps) => ReactNode
    const view = () => render(() => component({ sessionId: 'chat', isStreaming: true } as SessionTurnSummaryProps))
    view(); await Promise.resolve(); await Promise.resolve()
    const toggle = all(view()).find((node) => isValidElement<any>(node) && (node.props as { 'aria-pressed'?: boolean })['aria-pressed'] === false) as ReactElement<any>
    expect(all(view())).toContain('Language presets can send chat text to a speech provider even with a local engine.')
    toggle.props.onClick(); view()
    const options = vi.mocked(subscribeAutoReplies).mock.calls.at(-1)![2]
    await options.streaming!.prepare('**Olá.**', false)
    expect(call).toHaveBeenCalledWith('voice::speech::prepare', { text: '**Olá.**', complete: false })
    options.streaming!.onChunk('Olá.')
    expect(playback.enqueue).toHaveBeenCalledOnce()
    await playback.enqueue.mock.calls[0][0]()
    expect(call).toHaveBeenCalledWith('voice::speak', {
      text: 'Olá.', text_format: 'plain', local_only: false, require_provider: true, if_speech_version: 3, max_attempts: 2,
    }, { timeoutMs: 250_000 })
    options.onReply({ id: 'reply', text: '**Olá.**' })
    expect(playback.play).not.toHaveBeenCalled()
    options.onStarted()
    expect(playback.stop).toHaveBeenCalled()
  })
  it('can retry after installing a voice without remounting the chat', async () => {
    const speak = vi.fn()
    const registration = createVoiceTurnSummary({ iii: { call: speak } } as unknown as Host)
    const component = registration.render as (props: SessionTurnSummaryProps) => ReactNode
    const view = () => render(() => component({ sessionId: 'chat', isStreaming: false } as SessionTurnSummaryProps))
    view(); await Promise.resolve(); await Promise.resolve()
    type ButtonProps = { 'aria-label'?: string; disabled?: boolean; onClick: () => void }
    const button = (): ReactElement<ButtonProps> => {
      const found = all(view()).find((node) => isValidElement<ButtonProps>(node)
        && (node.props as ButtonProps)['aria-label'] === 'Read aloud')
      if (!isValidElement(found)) throw new Error('missing read aloud control')
      return found as ReactElement<ButtonProps>
    }
    vi.mocked(speak).mockRejectedValueOnce(new Error('Piper voice is missing; download it in Models'))
    expect(button().props.disabled).toBe(false)
    button().props.onClick()
    await Promise.resolve(); await Promise.resolve()
    expect(playback.state.phase).toBe('error')
    expect(button().props.disabled).toBe(false)
    // A successful download/configuration fix changes the next server result,
    // without a stale doctor snapshot permanently disabling the same component.
    vi.mocked(speak).mockResolvedValueOnce({ backend: 'piper', speech_id: 'ok', played: false, audio_base64: 'wav', mime: 'audio/wav' })
    button().props.onClick()
    await Promise.resolve(); await Promise.resolve()
    expect(playback.state.phase).toBe('speaking')
    expect(speak).toHaveBeenCalledTimes(2)
    expect(doctor).toHaveBeenCalledTimes(2)
    expect(speak).toHaveBeenLastCalledWith('voice::speak', {
      text: 'Hello.', text_format: 'markdown', local_only: false, if_speech_version: 3, max_attempts: 2,
    }, { timeoutMs: 250_000 })
  })
})
