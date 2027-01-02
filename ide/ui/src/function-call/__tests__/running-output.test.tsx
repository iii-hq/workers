import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import type { ReactElement, ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount } from '../../page/__tests__/bare-hooks'
import { RunningOutput, ShellExecView } from '../ExecView'
import { createShellCallRenderer } from '../index'

vi.mock('react', async (original) => ({
  ...(await original<typeof import('react')>()),
  ...(await import('../../page/__tests__/bare-hooks')).hooks,
}))

vi.mock('@iii-dev/console-ui', () => {
  const tag = ({ children }: { children?: ReactNode }) => <span>{children}</span>
  return {
    Badge: tag,
    Chip: tag,
    MetaRow: tag,
    EmptyState: tag,
    TerminalCommandLine: tag,
    TerminalStream: ({ text, ansi }: { text: string; ansi?: boolean }) => <pre data-ansi={ansi}>{text}</pre>,
    uiClasses: { pulse: 'pulse' },
  }
})

const ids = { sessionId: 's', callId: 'c' }
const response = (text: string, next = 10) => ({
  output: { next, text, started_at_ms: 700, now_ms: 3_700 },
})
function setup() {
  const call = vi.fn<(id: string, args: unknown) => Promise<unknown>>()
  let changed = () => {}
  const off = vi.fn()
  const list = vi.fn<() => Promise<unknown>>().mockResolvedValue({ functions: [{ function_id: 'iii::background::running' }] })
  const host = {
    iii: {
      call: (id: string, args: unknown) => (id === 'engine::functions::list' ? list() : call(id, args)),
      on: (_id: string, handler: () => void) => {
        changed = handler
        return () => {}
      },
      observe: () => off,
      addConnectionStateListener: () => () => {},
    },
  } as unknown as Host
  const tab = Object.assign(new EventTarget(), { hidden: false })
  vi.stubGlobal('document', tab)
  const hide = (hidden: boolean) => {
    tab.hidden = hidden
    tab.dispatchEvent(new Event('visibilitychange'))
  }
  return { host, call, hide, list, off, changed: () => changed() }
}

describe('the open shell command', () => {
  beforeEach(() => {
    vi.useFakeTimers()
  })
  afterEach(() => {
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  it('asks the harness for the newest lines, keeps them on an unchanged read and shows Output at the end when the row closes', async () => {
    const { host, call } = setup()
    call
      .mockResolvedValueOnce(response('old\nb\nc\nd\ne\nf\n<a>🦊\n'))
      .mockResolvedValueOnce(response(''))
      .mockResolvedValueOnce({})
      .mockResolvedValueOnce(response('new'))
    const row = mount(RunningOutput, { host, ...ids })
    const html = () => renderToStaticMarkup(row.result)
    await vi.advanceTimersByTimeAsync(0)
    expect(call).toHaveBeenCalledWith('iii::background::running', { session_id: 's', call_id: 'c' })
    expect(html()).toContain('b\nc\nd\ne\nf\n&lt;a&gt;🦊')
    expect(html()).not.toContain('old')
    expect(html()).not.toContain('data-ansi')
    expect(html()).toContain('3.0s')
    await vi.advanceTimersByTimeAsync(2_000)
    expect(call).toHaveBeenLastCalledWith('iii::background::running', { session_id: 's', call_id: 'c', after: 10 })
    expect(html()).toContain('🦊')
    await vi.advanceTimersByTimeAsync(2_000)
    expect(html()).not.toContain('🦊')
    expect(html()).toContain('Output at the end')
    await vi.advanceTimersByTimeAsync(2_000)
    expect(html()).not.toContain('new')
    row.unmount()
    await vi.advanceTimersByTimeAsync(10_000)
    expect(call).toHaveBeenCalledTimes(3)
  })

  it('ignores late answers after hiding or closing, and never overlaps polls', async () => {
    const { host, call, hide } = setup()
    let answer: ((value: unknown) => void) | undefined
    call.mockImplementation(
      () =>
        new Promise((resolve) => {
          answer = resolve
        }),
    )
    hide(true)
    const row = mount(RunningOutput, { host, ...ids })
    await vi.advanceTimersByTimeAsync(6_000)
    expect(call).not.toHaveBeenCalled()
    hide(false)
    await vi.advanceTimersByTimeAsync(6_000)
    expect(call).toHaveBeenCalledTimes(1)
    hide(true)
    answer?.(response('late'))
    await vi.advanceTimersByTimeAsync(6_000)
    expect(renderToStaticMarkup(row.result)).toContain('calling…')
    hide(false)
    row.unmount()
    answer?.(response('after closing'))
    hide(true)
    hide(false)
    await vi.advanceTimersByTimeAsync(6_000)
    expect(call).toHaveBeenCalledTimes(2)
  })

  it('stops polling on close and reads the whole snapshot again on reopen', async () => {
    const { host, call } = setup()
    call.mockResolvedValue(response('still here'))
    const first = mount(RunningOutput, { host, ...ids })
    await vi.advanceTimersByTimeAsync(0)
    expect(renderToStaticMarkup(first.result)).toContain('still here')
    first.unmount()
    await vi.advanceTimersByTimeAsync(6_000)
    expect(call).toHaveBeenCalledTimes(1)

    const reopened = mount(RunningOutput, { host, ...ids })
    await vi.advanceTimersByTimeAsync(0)
    expect(call).toHaveBeenCalledTimes(2)
    expect(call).toHaveBeenLastCalledWith('iii::background::running', { session_id: 's', call_id: 'c' })
    expect(renderToStaticMarkup(reopened.result)).toContain('still here')
    reopened.unmount()
  })

  it('shares one lookup and wakes open rows when the harness arrives', async () => {
    const { host, call, list, changed, off } = setup()
    list.mockResolvedValueOnce({ functions: [] }).mockRejectedValueOnce(new Error('offline'))
    call.mockResolvedValue(response('awake'))
    const first = mount(RunningOutput, { host, ...ids })
    const second = mount(RunningOutput, { host, ...ids, callId: 'other' })
    await vi.advanceTimersByTimeAsync(6_000)
    expect(list).toHaveBeenCalledTimes(1)
    expect(renderToStaticMarkup(first.result)).toContain('calling…')
    changed()
    await vi.advanceTimersByTimeAsync(2_000)
    expect(call).not.toHaveBeenCalled()
    first.unmount()
    expect(off).not.toHaveBeenCalled()
    changed()
    await vi.advanceTimersByTimeAsync(0)
    expect(call).toHaveBeenCalledTimes(1)
    expect(renderToStaticMarkup(second.result)).toContain('awake')
    second.unmount()
    expect(off).toHaveBeenCalledTimes(1)
  })

  it('waits quietly on an older harness', async () => {
    const { host, call } = setup()
    call.mockRejectedValue(new Error('function_not_found'))
    const row = mount(RunningOutput, { host, ...ids })
    await vi.advanceTimersByTimeAsync(10_000)
    expect(call).toHaveBeenCalledTimes(1)
    expect(renderToStaticMarkup(row.result)).toContain('calling…')
    row.unmount()
  })

  it('uses the transcript ids, skips approval and sandbox rows, and replaces the running pane with the final result', () => {
    const { host } = setup()
    const renderer = createShellCallRenderer(host)
    const message: FunctionCallMessage & { sessionId: string; functionCallId: string } = {
      role: 'function-call',
      id: 'different',
      functionId: 'shell::exec',
      input: { command: 'pwd' },
      running: true,
      sessionId: 's',
      functionCallId: 'c',
      createdAt: 1,
    }
    expect(renderer.tryRender({ ...message, pendingApproval: true })).toBeNull()
    const row = renderer.tryRenderRunning?.(message) as ReactElement<Parameters<typeof ShellExecView>[0]>
    expect(row.props).toMatchObject(ids)
    const html = (input: unknown) => renderToStaticMarkup(<ShellExecView {...row.props} input={input} />)
    expect(html({ command: 'pwd', target: { kind: 'sandbox', sandbox_id: 'box' } })).toContain('calling…')
    expect(renderToStaticMarkup(<ShellExecView {...row.props} callId={undefined} />)).toContain('calling…')
    const output = {
      stdout: 'final out',
      stderr: 'final err',
      exit_code: 0,
      duration_ms: 23,
      timed_out: false,
      stdout_truncated: false,
      stderr_truncated: false,
    }
    const final = renderToStaticMarkup(<ShellExecView {...row.props} running={false} output={output} />)
    expect(final.match(/final out/g)).toHaveLength(1)
    expect(final.match(/final err/g)).toHaveLength(1)
    expect(final).not.toContain('calling…')
  })
})
