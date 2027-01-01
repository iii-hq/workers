// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { type CompactNow, useCompactNow } from './use-compact-now'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

type Options = Parameters<typeof useCompactNow>[0]

let root: Root | null = null
let held: CompactNow | null = null
afterEach(() => {
  act(() => root?.unmount())
  root = null
})

function Probe(options: Options) {
  held = useCompactNow(options)
  return null
}

function render(options: Partial<Options>) {
  root ??= createRoot(document.createElement('div'))
  act(() =>
    root?.render(
      <Probe
        sessionId="s1"
        model="anthropic::claude-opus-5-5"
        backend={{}}
        command="iii"
        harnessName="iii"
        compacting={false}
        onSend={() => {}}
        {...options}
      />,
    ),
  )
}

describe('Compact now', () => {
  it('asks the harness once, waits, and says what came of it', async () => {
    let finish: (result: { status: 'ok'; tokensBefore: number }) => void =
      () => {}
    const compactSession = vi.fn(
      () =>
        new Promise<{ status: 'ok'; tokensBefore: number }>((resolve) => {
          finish = resolve
        }),
    )
    const backend = { compactSession } as unknown as Options['backend']
    render({ backend })
    act(() => held?.run())
    act(() => held?.run())
    expect(compactSession).toHaveBeenCalledTimes(1)
    expect(compactSession).toHaveBeenCalledWith(
      's1',
      'anthropic::claude-opus-5-5',
    )
    expect(held?.state.phase).toBe('running')
    await act(async () => finish({ status: 'ok', tokensBefore: 142_000 }))
    expect(held?.state).toMatchObject({
      phase: 'done',
      title: 'Compacted from 142k tokens',
    })
    // The answer is that conversation's alone.
    render({ backend, sessionId: 's2' })
    expect(held?.state.phase).toBe('idle')
  })

  it('tells a refusal from a failure', async () => {
    const compactSession = vi.fn()
    const backend = { compactSession } as unknown as Options['backend']
    compactSession.mockResolvedValue({ status: 'empty' })
    render({ backend })
    await act(async () => held?.run())
    expect(held?.state.phase).toBe('refused')
    compactSession.mockRejectedValue(new Error('offline'))
    await act(async () => held?.run())
    expect(held?.state).toMatchObject({ phase: 'failed', detail: 'offline' })
  })

  it('sends /compact to another agent that compacts', () => {
    const onSend = vi.fn()
    render({ command: 'message', harnessName: 'Claude Code', onSend })
    expect(held?.note).toBe('Sends /compact to Claude Code.')
    act(() => held?.run())
    expect(onSend).toHaveBeenCalledWith('/compact')
  })

  it('shows a compaction asked for elsewhere', () => {
    const backend = { compactSession: vi.fn() } as unknown as Options['backend']
    render({ backend, compacting: true })
    expect(held?.state.phase).toBe('running')
  })

  it('is absent where nothing compacts', () => {
    render({ command: null })
    expect(held).toBeNull()
    render({ command: 'iii', backend: {} })
    expect(held).toBeNull()
  })
})
