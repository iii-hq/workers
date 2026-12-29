import { Children, isValidElement, type ReactNode, type ReactElement } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Host, SessionTurnSummaryProps } from '@iii-dev/console-ui'
import { DictationController } from './dictation'
import { startCapture, type CaptureHandle } from './capture'
import { MicButton, useMicPointer } from './mic'
import { useBarTail } from './bar-tail'
import type { DictationStatus } from './dictation'
import { playerInChat } from '../read/player'
import { Reading } from '../read/reading'
import { readReply } from '../read/reply-button'
import { createVoiceTurnSummary } from '../turn-summary'
import { speak } from './client'
import { changeReading, DEFAULT_READING } from './reading-settings'
import { subscribeAutoReplies } from './voice-chat'

// Small deterministic hook host: real control code and controller, no DOM or
// new browser-test dependencies. Browser capture/transport remain simulated.
const hooks = vi.hoisted(() => ({ cursor: 0, values: [] as any[], effects: [] as Array<() => void>, cleanups: [] as Array<() => void> }))
const playback = vi.hoisted(() => ({ state: { phase: 'idle' } as any, play: vi.fn(), enqueue: vi.fn(), stop: vi.fn(),
  getState: () => playback.state, playing: () => null, seek: vi.fn(), pause: vi.fn(), resume: vi.fn(), setSound: vi.fn(), subscribe: () => () => {} }))
vi.mock('react', async (original) => {
  const react = await original<typeof import('react')>()
  return { ...react,
    useState(initial: any) {
      const i = hooks.cursor++
      if (!(i in hooks.values)) hooks.values[i] = typeof initial === 'function' ? initial() : initial
      return [hooks.values[i], (value: any) => { hooks.values[i] = typeof value === 'function' ? value(hooks.values[i]) : value }]
    },
    useRef(initial: any) {
      const i = hooks.cursor++
      return hooks.values[i] ?? (hooks.values[i] = { current: initial })
    },
    useCallback(fn: any) { return fn },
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
vi.mock('@iii-dev/console-ui', () => ({ IconButton: 'button' }))
vi.mock('./capture', () => ({
  startCapture: vi.fn(),
  micUnavailableReason: () => null,
  MIC_DENIED: 'microphone access was denied',
  MIC_INSECURE: 'the microphone needs a secure (https) page',
}))
vi.mock('./client', () => ({
  speak: vi.fn(),
  // The footer row asks the worker whether it should show at all.
  doctor: vi.fn(async () => ({ chat_controls: true, tts: { backend: 'piper', available: true, playing: 0 } })),
  dictationStart: (iii: any, req: any) => iii.call('voice::dictation::start', req),
  dictationStop: (iii: any, req: any) => iii.call('voice::dictation::stop', req),
}))
vi.mock('./playback', () => ({ BrowserPlayback: class { constructor() { return playback as any } } }))
vi.mock('./voice-chat', () => ({
  fetchSpokenReply: vi.fn(async () => ({ id: 'reply', text: 'Hello.' })),
  selectedChatText: vi.fn(() => ''), subscribeAutoReplies: vi.fn(() => () => {}),
}))
const chats = vi.hoisted(() => ({ seen: true }))
vi.mock('../read/shown', async (original) => ({ ...(await original<object>()), isChatSeen: () => chats.seen }))
vi.mock('../read/marked', async (original) => ({ ...(await original<object>()), startOf: () => () => 5 }))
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
const rowOf = (host: Host) => createVoiceTurnSummary(host, new Reading(host.iii))
/** Let what was started get as far as it can. */
const settle = async () => { for (let i = 0; i < 10; i++) await Promise.resolve() }
function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((yes) => { resolve = yes })
  return { promise, resolve }
}
beforeEach(() => {
  vi.clearAllMocks()
  hooks.cursor = 0; hooks.values = []; hooks.effects = []; hooks.cleanups = []
  vi.stubGlobal('window', globalThis)
  vi.stubGlobal('addEventListener', vi.fn()); vi.stubGlobal('removeEventListener', vi.fn())
  // Without the browser's locks a turn is given at once; `one-reader.test.ts` has them.
  vi.stubGlobal('navigator', {})
  chats.seen = true
  vi.stubGlobal('document', { addEventListener: vi.fn(), removeEventListener: vi.fn() })
  playback.state = { phase: 'idle' }
  playback.play.mockImplementation(async (synthesize) => {
    try { await synthesize(); playback.state = { phase: 'speaking' } }
    catch (error) { playback.state = { phase: 'error', message: (error as Error).message } }
  })
})
afterEach(() => {
  for (const cleanup of hooks.cleanups) cleanup?.()
  changeReading({ ...DEFAULT_READING })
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
  it('queues prepared streaming prose without replaying the final reply', async () => {
    const call = vi.fn(async () => ({ text: 'Olá.', max_chunk_chars: 600 }))
    const registration = rowOf({ iii: { call } } as unknown as Host)
    const component = registration.render as (props: SessionTurnSummaryProps) => ReactNode
    const view = () => render(() => component({ sessionId: 'chat', isStreaming: true } as SessionTurnSummaryProps))
    view(); await Promise.resolve(); await Promise.resolve()
    const toggle = all(view()).find((node) => isValidElement<any>(node) && (node.props as { 'aria-pressed'?: boolean })['aria-pressed'] === false) as ReactElement<any>
    toggle.props.onClick(); view(); view(); view()
    const options = vi.mocked(subscribeAutoReplies).mock.calls.at(-1)![2]
    await options.streaming!.prepare('**Olá.**', false)
    expect(call).toHaveBeenCalledWith('voice::speech::prepare', {
      text: '**Olá.**', complete: false, code: false, tables: true, links: true })
    // A switch changes nothing in the middle of an answer: part of it was read.
    changeReading({ code: true })
    await options.streaming!.prepare('**Olá.** E', false)
    expect(call).toHaveBeenLastCalledWith('voice::speech::prepare', expect.objectContaining({ code: false }))
    options.streaming!.onText!('reply', 'Olá.', 600)
    options.streaming!.onChunk('Olá.')
    expect(playback.enqueue).toHaveBeenCalledOnce()
    await playback.enqueue.mock.calls[0][0]()
    expect(speak).toHaveBeenCalledWith({ call }, { text: 'Olá.', text_format: 'plain', words: true, voice_chat: true })
    options.onReply({ id: 'reply', text: '**Olá.**' })
    expect(playback.play).not.toHaveBeenCalled()
    playback.stop.mockClear()
    options.onStarted()
    expect(playback.stop).toHaveBeenCalledOnce()
    await options.streaming!.prepare('Novo.', false)
    expect(call).toHaveBeenLastCalledWith('voice::speech::prepare', expect.objectContaining({ code: true }))
  })
  it('stops nothing that another chat, or another pane with the same one, is heard in', async () => {
    const host = { iii: { call: vi.fn(async () => ({ text: 'Hello.', max_chunk_chars: 600 })) } } as unknown as Host
    const reading = new Reading(host.iii)
    const component = createVoiceTurnSummary(host, reading).render as (props: SessionTurnSummaryProps) => ReactNode
    const view = () => render(() => component({ sessionId: 'chat', isStreaming: false } as SessionTurnSummaryProps))
    view(); await settle()
    const toggle = all(view()).find((node) => isValidElement<any>(node) && 'aria-pressed' in (node.props as object)) as ReactElement<any>
    toggle.props.onClick(); view(); view(); view()
    const options = vi.mocked(subscribeAutoReplies).mock.calls.at(-1)![2]
    await reading.reader.readMessage({ id: 'one', session: 'another chat', elements: () => [], asked: true }, 'Hello.')
    playback.stop.mockClear()
    options.onStarted()
    options.onError(new Error('gone'))
    expect(playback.stop).not.toHaveBeenCalled()

    // A voice chat in two panes.
    reading.reader.stop()
    reading.reader.grow({ id: 'two', session: 'twice', elements: () => [], asked: false }, 'Hello.', 600)
    const [first, second] = [reading.enter('twice'), reading.enter('twice')]
    playback.stop.mockClear()
    first()
    expect(playback.stop).not.toHaveBeenCalled()
    second()
    expect(playback.stop).toHaveBeenCalledOnce()
  })
  it('reads new answers by itself where somebody wants it: in the chat that is seen, after what they asked for', async () => {
    changeReading({ auto: true })
    const reading = new Reading({ call: vi.fn(async () => ({ text: 'Hello.', max_chunk_chars: 600 })) } as unknown as Host['iii'])
    const component = createVoiceTurnSummary({ iii: {} } as Host, reading).render as (props: SessionTurnSummaryProps) => ReactNode
    const view = () => render(() => component({ sessionId: 'chat', isStreaming: false } as SessionTurnSummaryProps))
    const on = () => {
      for (let i = 0; i < 4; i++) view()
      return all(view()).some((node) => isValidElement<any>(node) && (node.props as any)['aria-pressed'] === true)
    }
    vi.useFakeTimers()
    view(); await settle()
    expect(on()).toBe(true)
    expect(subscribeAutoReplies).toHaveBeenCalledOnce()
    // Behind another chat in its pane, and in front again.
    chats.seen = false; vi.advanceTimersByTime(400)
    expect(on()).toBe(false)
    chats.seen = true; vi.advanceTimersByTime(400)
    expect(on()).toBe(true)
    // Something else is read, to its end.
    await reading.reader.readMessage({ id: 'one', session: 'another chat', elements: () => [], asked: true }, 'Hello.')
    expect(on()).toBe(false)
    playback.state = { phase: 'idle' }
    expect(on()).toBe(true)
    // Stop in another chat is none here; the one for this chat holds.
    reading.stop()
    expect(on()).toBe(true)
    reading.reader.grow({ id: 'two', session: 'chat', elements: () => [], asked: false }, 'Hello.', 600)
    reading.stop()
    expect(on()).toBe(false)
  })
  it('stays on when it is switched on after something was read, and goes off when something else is', async () => {
    const host = { iii: { call: vi.fn(async () => ({ text: 'Hello.', max_chunk_chars: 600 })) } } as unknown as Host
    const reading = new Reading(host.iii)
    const component = createVoiceTurnSummary(host, reading).render as (props: SessionTurnSummaryProps) => ReactNode
    const view = () => render(() => component({ sessionId: 'chat', isStreaming: false } as SessionTurnSummaryProps))
    const asked = (session: string) => reading.reader.readMessage({ id: 'one', session, elements: () => [], asked: true }, 'Hello.')
    const toggle = () => all(view()).find((node) => isValidElement<any>(node) && 'aria-pressed' in (node.props as object)) as ReactElement<any>
    view(); await settle()
    await asked('chat')
    toggle().props.onClick(); view()
    expect(toggle().props['aria-pressed']).toBe(true)
    reading.reader.grow({ id: 'two', session: 'chat', elements: () => [], asked: false }, 'Hello.', 600)
    reading.stop(); view()
    expect(toggle().props['aria-pressed']).toBe(false)
    toggle().props.onClick(); view()
    expect(toggle().props['aria-pressed']).toBe(true)
    await asked('another chat'); view()
    expect(toggle().props['aria-pressed']).toBe(false)
    // And this chat's row says nothing of what is read in the other one.
    playback.state = { phase: 'speaking' }
    expect(all(view()).some((node) => isValidElement<any>(node) && (node.props as any)['aria-label'] === 'Stop reading aloud')).toBe(false)
  })
  it('switched off in one pane, it is off in the other as well, and can be switched on again', async () => {
    const reading = new Reading({ call: vi.fn() } as unknown as Host['iii'])
    const component = createVoiceTurnSummary({ iii: {} } as Host, reading).render as (props: SessionTurnSummaryProps) => ReactNode
    const view = () => render(() => component({ sessionId: 'chat', isStreaming: false } as SessionTurnSummaryProps))
    const toggle = () => all(view()).find((node) => isValidElement<any>(node) && 'aria-pressed' in (node.props as object)) as ReactElement<any>
    view(); await settle()
    toggle().props.onClick(); view()
    expect(reading.stopsOf('chat')).toBe(0)
    toggle().props.onClick(); view()
    // What the other pane goes by.
    expect(reading.stopsOf('chat')).toBe(1)
    expect(toggle().props['aria-pressed']).toBe(false)
    toggle().props.onClick(); view()
    expect(toggle().props['aria-pressed']).toBe(true)
  })
  it('still says why it went off once the player is silent again', async () => {
    const reading = new Reading({ call: vi.fn() } as unknown as Host['iii'])
    const component = createVoiceTurnSummary({ iii: {} } as Host, reading).render as (props: SessionTurnSummaryProps) => ReactNode
    const view = () => render(() => component({ sessionId: 'chat', isStreaming: false } as SessionTurnSummaryProps))
    const says = () => all(view()).filter((node) => node === 'No voice.').length
    const toggle = () => all(view()).find((node) => isValidElement<any>(node) && 'aria-pressed' in (node.props as object)) as ReactElement<any>
    view(); await settle()
    toggle().props.onClick(); view()
    reading.reader.grow({ id: 'two', session: 'chat', elements: () => [], asked: false }, 'Hello.', 600)
    playback.state = { phase: 'error', message: 'No voice.' }
    view()
    expect(says()).toBe(1)
    playback.state = { phase: 'idle' }
    expect(says()).toBe(1)
    toggle().props.onClick()
    expect(says()).toBe(0)
  })
  it('keeps the player while the voice waits for more of an answer, and only then', () => {
    const reading = new Reading({ call: vi.fn() } as unknown as Host['iii'])
    const component = playerInChat(reading).render as (props: SessionTurnSummaryProps) => ReactNode
    const shown = (sessionId: string, isStreaming: boolean) =>
      render(() => component({ sessionId, isStreaming } as SessionTurnSummaryProps)) !== null
    expect(shown('chat', true)).toBe(false)
    reading.reader.grow({ id: 'one', session: 'chat', elements: () => [], asked: false }, 'Hello.', 600)
    expect(shown('chat', true)).toBe(true)
    expect(shown('another chat', true)).toBe(false)
    expect(shown('chat', false)).toBe(false)
    reading.stop()
    expect(shown('chat', true)).toBe(false)
  })
  it('can retry after installing a voice without remounting the chat', async () => {
    const call = vi.fn(async () => ({ text: 'Hello.', max_chunk_chars: 600 }))
    const registration = rowOf({ iii: { call } } as unknown as Host)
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
    await settle()
    expect(playback.state.phase).toBe('error')
    expect(button().props.disabled).toBe(false)
    // A successful download/configuration fix changes the next server result,
    // without a stale doctor snapshot permanently disabling the same component.
    vi.mocked(speak).mockResolvedValueOnce({ backend: 'piper', speech_id: 'ok', played: false, audio_base64: 'wav', mime: 'audio/wav' })
    button().props.onClick()
    await settle()
    expect(playback.state.phase).toBe('speaking')
    expect(speak).toHaveBeenCalledTimes(2)
    expect(speak).toHaveBeenLastCalledWith({ call }, { text: 'Hello.', text_format: 'plain', words: true })
  })
  it('offers Stop under a reply that a voice chat still reads, and in no other chat', () => {
    const reading = new Reading({ call: vi.fn() } as unknown as Host['iii'])
    const Button = readReply(reading).render
    const label = (sessionId: string) => (render(() => Button({ sessionId, messageId: 'entry', text: 'Hi.', element: () => null } as never)) as ReactElement<any>).props.label
    reading.reader.grow({ id: 'entry', session: 'chat', elements: () => [], asked: false }, 'Hi.', 600)
    playback.state = { phase: 'speaking' }
    expect(label('chat')).toBe('Stop reading aloud')
    expect(label('another')).toBe('Read aloud')
    playback.state = { phase: 'idle' }
    expect(label('chat')).toBe('Read aloud')
  })
  it('reads a reply from its marked text on, and from the start when the mark is elsewhere', () => {
    const reading = new Reading({ call: vi.fn() } as unknown as Host['iii'])
    const read = vi.spyOn(reading.reader, 'readMessage').mockResolvedValue()
    const Button = readReply(reading).render
    const [inside, outside] = [{}, {}]
    const element = { contains: (node: object) => node === inside }
    const button = () => render(() => Button({ sessionId: 'chat', messageId: 'entry', text: 'Hello there.', element: () => element } as never)) as ReactElement<any>
    const mark = (node: object | null) => vi.stubGlobal('getSelection', () => ({ rangeCount: node ? 1 : 0, isCollapsed: !node,
      getRangeAt: () => ({ startContainer: node, cloneRange: () => ({ startContainer: node }) }) }))
    const starts = () => { const start = read.mock.lastCall![2]; return start ? start('') : null }
    mark(inside)
    button().props.onPointerDown()
    // A finger lets go of the mark before the click comes.
    mark(null)
    expect(button().props.tooltip).toContain('marked')
    button().props.onClick({ detail: 1 })
    expect(starts()).toBe(5)
    mark(outside)
    button().props.onPointerDown()
    expect(button().props.tooltip).toBeUndefined()
    button().props.onClick({ detail: 1 })
    expect(starts()).toBeNull()
    // By the keyboard.
    mark(inside)
    button().props.onClick({ detail: 0 })
    expect(starts()).toBe(5)
  })
  it('stops what the part that went off reads, and nothing of the other', async () => {
    const reading = new Reading({ call: vi.fn(async () => ({ text: 'Hi.', max_chunk_chars: 600 })) } as unknown as Host['iii'])
    const { reader } = reading
    const chat = () => reader.grow({ id: 'entry', session: 'chat', elements: () => [], asked: false }, 'Hi.', 600)
    chat()
    reading.setParts({ read_aloud: false, voice_chat: true })
    expect(reader.now()?.id).toBe('entry')
    reading.setParts({ read_aloud: true, voice_chat: false })
    expect(reader.now()).toBeNull()
    await reader.readMessage({ id: 'asked', session: 'chat', elements: () => [], asked: true }, 'Hi.')
    reading.setParts({ read_aloud: true, voice_chat: true })
    expect(reader.now()?.id).toBe('asked')
    reading.setParts({ read_aloud: false, voice_chat: true })
    expect(reader.now()).toBeNull()
  })
  it('goes on with a voice chat when reading aloud is switched off, and ends it with its own switch', async () => {
    const host = { iii: { call: vi.fn(async () => ({ text: 'Hi.', max_chunk_chars: 600 })) } } as unknown as Host
    const reading = new Reading(host.iii)
    const Row = createVoiceTurnSummary(host, reading).render as (props: SessionTurnSummaryProps) => ReactNode
    const end = vi.fn()
    vi.mocked(subscribeAutoReplies).mockReturnValue(end)
    const view = () => render(() => Row({ sessionId: 'chat', isStreaming: false } as SessionTurnSummaryProps))
    const toggle = () => all(view()).find((node) => isValidElement<any>(node) && 'aria-pressed' in (node.props as object)) as ReactElement<any> | undefined
    view(); await settle()
    toggle()!.props.onClick(); view(); view(); view()
    expect(toggle()!.props['aria-pressed']).toBe(true)
    reading.setParts({ read_aloud: false, voice_chat: true }); view(); view()
    expect(toggle()!.props['aria-pressed']).toBe(true)
    expect(all(view()).some((node) => isValidElement<any>(node) && (node.props as any)['aria-label'] === 'Read aloud')).toBe(false)
    expect(end).not.toHaveBeenCalled()
    reading.setParts({ read_aloud: true, voice_chat: false }); view(); view()
    expect(toggle()).toBeUndefined()
    expect(end).toHaveBeenCalledOnce()
  })
})
