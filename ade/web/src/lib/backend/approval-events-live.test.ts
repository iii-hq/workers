import { describe, expect, it, vi } from 'vitest'
import type { IiiClient } from '@/lib/iii-client'
import type {
  PendingApprovalRecord,
  PendingResolvedEvent,
} from '@/types/iii-agent-event'
import {
  acceptPendingApprovalRevision,
  approvalBelongsToConversationTree,
  listPendingApprovals,
  pendingApprovalKey,
  pendingApprovalRevision,
  startApprovalEventsSubscription,
  watchPendingApprovals,
} from './approval-events-live'

function fakeClient(listResult?: unknown) {
  const observers: Array<{
    source: { function_id: string; filters?: unknown }
    target: string
  }> = []
  const handlers = new Map<string, (p: unknown) => void>()
  const offHandler = vi.fn()
  const disposeObserver = vi.fn()

  const on = vi.fn((fn: string, h: (p: unknown) => void) => {
    handlers.set(fn, h)
    return offHandler
  })
  const observe = vi.fn(
    (source: { function_id: string; filters?: unknown }, target: string) => {
      observers.push({ source, target })
      return disposeObserver
    },
  )
  const call = vi.fn(async () => listResult)

  const client = {
    browserId: 'console-test',
    on,
    observe,
    call,
    addConnectionStateListener: vi.fn(),
    dispose: vi.fn(async () => {}),
  } as unknown as IiiClient

  return {
    client,
    observers,
    call,
    offHandler,
    disposeObserver,
    fire: (fn: string, payload: unknown) => handlers.get(fn)?.(payload),
  }
}

const record: PendingApprovalRecord = {
  function_call_id: 'fc-1',
  function_id: 'shell::fs::write',
  session_id: 'sess-1',
  turn_id: 't-1',
  pending_at: 0,
  expires_at: 1000,
  status: 'pending',
}

describe('startApprovalEventsSubscription', () => {
  it('observes both pending functions scoped to the session', () => {
    const { client, observers } = fakeClient()
    startApprovalEventsSubscription(client, 'sess-1', {
      onCreated: () => {},
      onResolved: () => {},
    })
    const filters = { 'input.session_id': { $eq: 'sess-1' } }
    expect(observers).toEqual([
      {
        source: { function_id: 'approval::on-pending-created', filters },
        target: 'iii::console::approval_pending_created::console-test',
      },
      {
        source: { function_id: 'approval::on-pending-resolved', filters },
        target: 'iii::console::approval_pending_resolved::console-test',
      },
    ])
  })

  it('routes created/resolved payloads to their handlers', () => {
    const { client, fire } = fakeClient()
    const onCreated = vi.fn()
    const onResolved = vi.fn()
    startApprovalEventsSubscription(client, 'sess-1', { onCreated, onResolved })

    fire('iii::console::approval_pending_created', record)
    expect(onCreated).toHaveBeenCalledWith(record)

    const resolved: PendingResolvedEvent = {
      function_call_id: 'fc-1',
      function_id: 'shell::fs::write',
      session_id: 'sess-1',
      turn_id: 't-1',
      outcome: 'deny',
      resolved_at: 9,
    }
    fire('iii::console::approval_pending_resolved', resolved)
    expect(onResolved).toHaveBeenCalledWith(resolved)
  })

  it('drops both handlers and disposes both observers on cleanup', () => {
    const { client, offHandler, disposeObserver } = fakeClient()
    const stop = startApprovalEventsSubscription(client, 'sess-1', {
      onCreated: () => {},
      onResolved: () => {},
    })
    stop()
    expect(offHandler).toHaveBeenCalledTimes(2)
    expect(disposeObserver).toHaveBeenCalledTimes(2)
  })

  it('can observe unscoped events for a parent chat that filters descendants client-side', () => {
    const { client, observers, fire } = fakeClient()
    const onCreated = vi.fn()
    const onResolved = vi.fn()
    startApprovalEventsSubscription(client, undefined, {
      onCreated,
      onResolved,
    })
    expect(observers.map(({ source }) => source.filters)).toEqual([
      undefined,
      undefined,
    ])

    fire('iii::console::approval_pending_created', record)
    expect(onCreated).toHaveBeenCalledWith(record)

    const resolved: PendingResolvedEvent = {
      function_call_id: 'fc-1',
      function_id: 'shell::fs::write',
      session_id: 'sess-1',
      turn_id: 't-1',
      outcome: 'allow',
      resolved_at: 9,
    }
    fire('iii::console::approval_pending_resolved', resolved)
    expect(onResolved).toHaveBeenCalledWith(resolved)
  })
})

describe('listPendingApprovals', () => {
  it('returns the pending array from the response', async () => {
    const { client, call } = fakeClient({ pending: [record] })
    expect(await listPendingApprovals(client, 'sess-1')).toEqual([record])
    expect(call).toHaveBeenCalledWith('approval::list-pending', {
      session_id: 'sess-1',
    })
  })

  it('returns [] when the response carries no pending list', async () => {
    const { client } = fakeClient({})
    expect(await listPendingApprovals(client, 'sess-1')).toEqual([])
  })

  it('reads the full pending inbox when descendant filtering is client-side', async () => {
    const { client, call } = fakeClient({ pending: [record] })
    expect(await listPendingApprovals(client)).toEqual([record])
    expect(call).toHaveBeenCalledWith('approval::list-pending', {
      limit: 500,
    })
  })
})

describe('pending approval revisions', () => {
  it('distinguishes a filesystem follow-up from the generic approval for the same call', () => {
    const followUp: PendingApprovalRecord = {
      ...record,
      pending_at: 10,
      kind: 'filesystem_access',
      access_request: {
        requested_root: '/private/tmp',
        attempted_path: '/private/tmp',
        error_code: 'S220',
      },
    }

    const seen = new Map<string, PendingApprovalRecord>()
    expect(acceptPendingApprovalRevision(seen, record)).toBe(true)
    expect(acceptPendingApprovalRevision(seen, { ...record })).toBe(false)
    expect(pendingApprovalKey(record)).toBe(pendingApprovalKey(followUp))
    expect(pendingApprovalRevision(record)).not.toBe(
      pendingApprovalRevision(followUp),
    )
    expect(acceptPendingApprovalRevision(seen, followUp)).toBe(true)
    expect(acceptPendingApprovalRevision(seen, { ...followUp })).toBe(false)
    // A slow list-pending reply still has the hold before it.
    expect(acceptPendingApprovalRevision(seen, record)).toBe(false)
    expect(acceptPendingApprovalRevision(seen, { ...followUp })).toBe(false)
  })
})

describe('approvalBelongsToConversationTree', () => {
  const conversations = [
    { id: 'root' },
    { id: 'child', parentId: 'root' },
    { id: 'grandchild', parentId: 'child' },
    { id: 'other' },
  ]

  it('includes the root, direct children during creation, and known deeper descendants', () => {
    expect(
      approvalBelongsToConversationTree(
        { session_id: 'root', session_metadata: null },
        'root',
        conversations,
      ),
    ).toBe(true)
    expect(
      approvalBelongsToConversationTree(
        {
          session_id: 'new-child',
          session_metadata: { parent_session_id: 'root' },
        },
        'root',
        conversations,
      ),
    ).toBe(true)
    expect(
      approvalBelongsToConversationTree(
        { session_id: 'grandchild', session_metadata: null },
        'root',
        conversations,
      ),
    ).toBe(true)
  })

  it('excludes unrelated sessions', () => {
    expect(
      approvalBelongsToConversationTree(
        { session_id: 'other', session_metadata: null },
        'root',
        conversations,
      ),
    ).toBe(false)
  })
})

describe('watchPendingApprovals', () => {
  const at = (over: Partial<PendingApprovalRecord>) => ({ ...record, ...over })
  const two = at({ function_call_id: 'fc-2', turn_id: 't-2' })
  const three = at({ function_call_id: 'fc-3', pending_at: 7 })

  /** Everything it says, in order; the list answers when `answer` is called. */
  function follow() {
    let answer: (list: unknown) => void = () => {}
    let fail: (error: unknown) => void = () => {}
    const fake = fakeClient()
    fake.call.mockImplementation(
      () =>
        new Promise((resolve, reject) => {
          answer = resolve
          fail = reject
        }),
    )
    const said: string[] = []
    const stop = watchPendingApprovals(fake.client, undefined, {
      onPending: (r) =>
        said.push(`${r.approved ? 'runs' : 'waits'} ${r.function_call_id}`),
      onResolved: (e) => said.push(`over ${e.function_call_id}`),
      onListed: (held) =>
        said.push(`all ${[...held].map((h) => h.join(' ')).join(', ')}`),
      onListFailed: () => said.push('no list'),
    })
    return {
      said,
      stop,
      created: (r: PendingApprovalRecord) =>
        fake.fire('iii::console::approval_pending_created', r),
      resolved: (id: string, resolved_at: number) =>
        fake.fire('iii::console::approval_pending_resolved', {
          ...record,
          function_call_id: id,
          outcome: 'allow',
          resolved_at,
        }),
      answer: async (list: unknown) => {
        answer(list)
        await new Promise((r) => setTimeout(r, 0))
      },
      fail: async () => {
        fail(new Error('away'))
        await new Promise((r) => setTimeout(r, 0))
      },
    }
  }

  it('says who waits, then that this is all', async () => {
    const f = follow()
    await f.answer({ pending: [record, two] })
    expect(f.said).toEqual([
      'waits fc-1',
      'waits fc-2',
      'all sess-1:fc-1 t-1, sess-1:fc-2 t-2',
    ])
  })

  it('counts an allowed call as running, not as waiting', async () => {
    const f = follow()
    await f.answer({ pending: [at({ approved: true }), two] })
    expect(f.said).toEqual(['runs fc-1', 'waits fc-2', 'all sess-1:fc-2 t-2'])
  })

  it('knows what happened while the list was on its way', async () => {
    const f = follow()
    f.created(three)
    f.resolved('fc-1', 5)
    f.created(three)
    await f.answer({ pending: [record, two] })
    expect(f.said).toEqual([
      'waits fc-3',
      'over fc-1',
      'waits fc-2',
      'all sess-1:fc-3 t-1, sess-1:fc-2 t-2',
    ])
  })

  it('keeps a new question when the list still has the old, allowed one', async () => {
    const f = follow()
    f.created(three)
    await f.answer({
      pending: [at({ ...three, pending_at: 0, approved: true })],
    })
    expect(f.said).toEqual(['waits fc-3', 'all sess-1:fc-3 t-1'])
  })

  it('asks for a call that is held again after its first yes', async () => {
    const f = follow()
    f.resolved('fc-3', 5)
    await f.answer({ pending: [three] })
    expect(f.said).toEqual(['over fc-3', 'waits fc-3', 'all sess-1:fc-3 t-1'])
  })

  it('does not call a part of the list all of it', async () => {
    const more = follow()
    await more.answer({ pending: [record], next_cursor: 'c' })
    expect(more.said).toEqual(['waits fc-1'])
    const none = follow()
    await none.answer({})
    expect(none.said).toEqual([])
    const failed = follow()
    await failed.fail()
    expect(failed.said).toEqual(['no list'])
  })

  it('says nothing after it was stopped', async () => {
    const f = follow()
    f.stop()
    await f.answer({ pending: [record] })
    expect(f.said).toEqual([])
  })
})
