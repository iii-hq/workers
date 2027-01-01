import { describe, expect, it, vi } from 'vitest'
import { listNeedsYou, startNeedsYouSubscription } from './needs-you'

type ListClient = Parameters<typeof listNeedsYou>[0]

describe('listNeedsYou', () => {
  it('reads every session at once and sorts the kinds into two needs', async () => {
    const call = vi.fn(async () => ({
      items: [
        { session_id: 'held', kind: 'approval' },
        { session_id: 'card', kind: 'permission' },
        { session_id: 'folder', kind: 'trust' },
        { session_id: 'letter', kind: 'message' },
        { session_id: 'asked', kind: 'question' },
        { session_id: 'shell', kind: 'terminal' },
        { session_id: 'mac', kind: 'action', summary: 'Wake the Mac' },
        // Stays until a retry, however far the chat has gone on.
        { session_id: 'relay', kind: 'relay_failed' },
        { session_id: 'newer', kind: 'something-new' },
        { kind: 'approval' },
      ],
    }))
    const needs = await listNeedsYou({ call } as unknown as ListClient)
    expect(call.mock.calls).toEqual([
      ['harness::needs-you::list', {}, { timeoutMs: 10_000 }],
    ])
    expect(Object.fromEntries(needs)).toEqual({
      held: 'approval',
      card: 'approval',
      folder: 'approval',
      letter: 'approval',
      asked: 'input',
      shell: 'input',
      mac: 'action',
    })
  })

  it("tells iii's question, after which it goes on, from one that holds a turn", async () => {
    const items = [
      { session_id: 'own', kind: 'question', harness: 'iii' },
      { session_id: 'codex', kind: 'question', harness: 'codex' },
      { session_id: 'both', kind: 'question', harness: 'iii' },
      { session_id: 'both', kind: 'approval', harness: 'iii' },
    ]
    const call = async () => ({ items })
    const needs = await listNeedsYou({ call } as unknown as ListClient)
    expect(Object.fromEntries(needs)).toEqual({
      own: 'question',
      codex: 'input',
      both: 'approval',
    })
  })

  it('marks the root chat for a sub-agent’s held call, not for its card', async () => {
    const items = [
      { session_id: 'sub-0', root_session_id: 'root-0', kind: 'action' },
      { session_id: 'sub-1', root_session_id: 'root-1', kind: 'approval' },
      { session_id: 'sub-2', root_session_id: 'root-2', kind: 'question' },
    ]
    const call = async () => ({ items })
    const needs = await listNeedsYou({ call } as unknown as ListClient)
    expect(Object.fromEntries(needs)).toEqual({
      'sub-0': 'action',
      'root-0': 'action',
      'sub-1': 'approval',
      'root-1': 'approval',
      'sub-2': 'input',
    })
  })

  it('puts an approval before a question, and a question before what the person can do', async () => {
    const items = [
      { session_id: 'a', kind: 'question' },
      { session_id: 'a', kind: 'approval' },
      { session_id: 'b', kind: 'approval' },
      { session_id: 'b', kind: 'question' },
      { session_id: 'c', kind: 'question', harness: 'iii' },
      { session_id: 'c-1', root_session_id: 'c', kind: 'action' },
    ]
    const call = async () => ({ items })
    const needs = await listNeedsYou({ call } as unknown as ListClient)
    expect(Object.fromEntries(needs)).toMatchObject({
      a: 'approval',
      b: 'approval',
      c: 'question',
    })
  })
})

describe('startNeedsYouSubscription', () => {
  it('reads again once calls reach it, and not after it was stopped', async () => {
    const active: (() => void)[] = []
    const observe = () =>
      Object.assign(() => {}, {
        ready: () => new Promise<void>((done) => active.push(done)),
      })
    const onChanged = vi.fn()
    const stop = startNeedsYouSubscription(
      {
        browserId: 'tab-1',
        on: () => () => {},
        observe,
      } as unknown as Parameters<typeof startNeedsYouSubscription>[0],
      onChanged,
    )
    expect(onChanged).not.toHaveBeenCalled()
    active[0]()
    await Promise.resolve()
    await Promise.resolve()
    expect(onChanged).toHaveBeenCalledTimes(1)
    stop()
    active[1]()
    await Promise.resolve()
    await Promise.resolve()
    expect(onChanged).toHaveBeenCalledTimes(1)
  })

  it('observes every session once and lets go of both ends', () => {
    const offHandler = vi.fn()
    const offObserver = vi.fn()
    let ring = () => {}
    const observe = vi.fn(() => offObserver)
    const onChanged = vi.fn()
    const stop = startNeedsYouSubscription(
      {
        browserId: 'tab-1',
        on: (_id: string, handler: () => void) => {
          ring = handler
          return offHandler
        },
        observe,
      } as unknown as Parameters<typeof startNeedsYouSubscription>[0],
      onChanged,
    )
    expect(observe.mock.calls).toEqual([
      [
        { function_id: 'harness::on-needs-you' },
        'iii::console::needs_you_changed::tab-1',
      ],
      // A harness that starts again has a new index and rings for nothing.
      [
        { function_id: 'harness::on-ready' },
        'iii::console::needs_you_changed::tab-1',
      ],
    ])
    ring()
    expect(onChanged).toHaveBeenCalledTimes(1)
    stop()
    expect(offHandler).toHaveBeenCalledTimes(1)
    expect(offObserver).toHaveBeenCalledTimes(2)
  })
})
