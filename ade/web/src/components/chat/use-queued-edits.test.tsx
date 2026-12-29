// @vitest-environment jsdom

import { act, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { UserMessage } from '@/types/chat'
import { useQueuedEdits } from './use-queued-edits'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const mounted: Array<() => void> = []
afterEach(() => {
  for (const unmount of mounted.splice(0)) unmount()
})

function renderHook<T>(use: () => T) {
  const container = document.createElement('div')
  const root = createRoot(container)
  let latest: T | undefined
  function Probe() {
    latest = use()
    return null
  }
  act(() => root.render(<Probe />))
  mounted.push(() => act(() => root.unmount()))
  return {
    result: {
      get current() {
        return latest as T
      },
    },
  }
}

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((r) => {
    resolve = r
  })
  return { promise, resolve }
}

const queued: UserMessage = {
  id: 'q1',
  role: 'user',
  content: 'original ask',
  createdAt: 1,
} as UserMessage

function setup(opts: {
  removeQueued: (cid: string, id: string) => Promise<boolean>
  listQueued?: (cid: string) => Promise<{ id: string }[]>
  canSend?: boolean
  isPaused?: (id: string) => boolean
  holdQueued?: (cid: string, id: string, held: boolean) => Promise<boolean>
  editPaused?: (cid: string, id: string) => Promise<boolean> | undefined
}) {
  const send = vi.fn()
  const keepAsDraft = vi.fn()
  const drafted: string[] = []
  const warn = vi.fn()
  const hook = renderHook(() => {
    const [drafts, setDrafts] = useState<UserMessage[]>([queued])
    const ref = { current: drafts }
    const edits = useQueuedEdits({
      conversationId: 'c1',
      isPaused: opts.isPaused,
      holdQueued: opts.holdQueued,
      editPaused: opts.editPaused,
      removeQueued: opts.removeQueued,
      listQueued: opts.listQueued,
      queuedDraftsRef: ref,
      setQueuedDrafts: setDrafts,
      send,
      canSend: () => opts.canSend ?? true,
      keepAsDraft: (chat, payload, reason, id) => {
        drafted.push(id)
        keepAsDraft(chat, payload, reason)
      },
      warn,
    })
    return { drafts, edits }
  })
  return { hook, send, keepAsDraft, drafted, warn }
}

const flush = () => act(async () => {})

describe('useQueuedEdits', () => {
  it('holds a browsed message until its edit settles, then sends the edit', async () => {
    const { hook, send } = setup({ removeQueued: async () => true })
    act(() => void hook.result.current.edits.reserve('q1'))
    expect(hook.result.current.edits.held.has('q1')).toBe(true)
    await flush()
    act(() =>
      hook.result.current.edits.edit('q1', { text: 'edited', attachments: [] }),
    )
    await flush()
    expect(send).toHaveBeenCalledWith(
      { text: 'edited', attachments: [] },
      'edit',
      'q1',
    )
    expect(hook.result.current.edits.held.size).toBe(0)
    expect(hook.result.current.drafts).toEqual([])
  })

  it('a paused message leaves the queue only with an edit', async () => {
    const removeQueued = vi.fn(async () => true)
    const { hook, send, keepAsDraft } = setup({
      removeQueued,
      isPaused: () => true,
    })
    const { edits } = hook.result.current
    act(() => void edits.reserve('q1'))
    expect(hook.result.current.edits.held.has('q1')).toBe(true)
    act(() => edits.release('q1'))
    await flush()
    expect(removeQueued).not.toHaveBeenCalled()
    expect(send).not.toHaveBeenCalled()
    expect(keepAsDraft).not.toHaveBeenCalled()
    expect(hook.result.current.edits.held.size).toBe(0)
    expect(hook.result.current.drafts).toEqual([queued])

    act(() => void edits.reserve('q1'))
    act(() => edits.edit('q1', { text: 'edited', attachments: [] }))
    await flush()
    expect(removeQueued).toHaveBeenCalledOnce()
    expect(send).toHaveBeenCalledExactlyOnceWith(
      { text: 'edited', attachments: [] },
      'edit',
      'q1',
    )
    expect(hook.result.current.drafts).toEqual([])
  })

  it('never sends an edit whose original already reached the agent', async () => {
    // Enter lands before the reservation answers; the original drained.
    const reservation = deferred<boolean>()
    const removeQueued = vi
      .fn()
      .mockReturnValueOnce(reservation.promise)
      .mockResolvedValue(false)
    const { hook, send, keepAsDraft } = setup({ removeQueued })
    act(() => void hook.result.current.edits.reserve('q1'))
    act(() =>
      hook.result.current.edits.edit('q1', { text: 'edited', attachments: [] }),
    )
    reservation.resolve(false)
    await flush()
    expect(send).not.toHaveBeenCalled()
    expect(keepAsDraft).toHaveBeenCalledWith(
      'c1',
      { text: 'edited', attachments: [] },
      'edit',
    )
    // Delivered, so its row stays to pop when the transcript row lands.
    expect(hook.result.current.drafts).toEqual([queued])
    expect(hook.result.current.edits.held.size).toBe(0)
  })

  it('sends the edit once a retried removal confirms the original is out', async () => {
    // The first unqueue failed, but the queue still lists the message, so
    // it was not removed and Enter may try again.
    const removeQueued = vi
      .fn()
      .mockRejectedValueOnce(new Error('timeout'))
      .mockResolvedValue(true)
    const { hook, send } = setup({
      removeQueued,
      listQueued: async () => [{ id: 'q1' }],
    })
    act(() => void hook.result.current.edits.reserve('q1'))
    await flush()
    act(() =>
      hook.result.current.edits.edit('q1', { text: 'edited', attachments: [] }),
    )
    await flush()
    expect(send).toHaveBeenCalledTimes(1)
  })

  it('keeps an edit as a draft when the chat cannot send', async () => {
    const { hook, send, keepAsDraft } = setup({
      removeQueued: async () => true,
      canSend: false,
    })
    act(() => void hook.result.current.edits.reserve('q1'))
    await flush()
    act(() =>
      hook.result.current.edits.edit('q1', { text: 'edited', attachments: [] }),
    )
    await flush()
    expect(send).not.toHaveBeenCalled()
    expect(keepAsDraft).toHaveBeenCalledWith(
      'c1',
      { text: 'edited', attachments: [] },
      'edit',
    )
  })

  it('keeps a released original as a draft when the chat cannot send', async () => {
    const { hook, send, keepAsDraft } = setup({
      removeQueued: async () => true,
      canSend: false,
    })
    act(() => void hook.result.current.edits.reserve('q1'))
    await flush()
    act(() => hook.result.current.edits.release('q1'))
    await flush()
    expect(send).not.toHaveBeenCalled()
    expect(keepAsDraft).toHaveBeenCalledWith(
      'c1',
      { text: 'original ask', attachments: [] },
      'original',
    )
  })

  it('a message paused while its release is out is not sent by that release', async () => {
    const reservation = deferred<boolean>()
    let paused = false
    const { hook, send } = setup({
      removeQueued: () => reservation.promise,
      isPaused: () => paused,
    })
    act(() => void hook.result.current.edits.reserve('q1'))
    act(() => hook.result.current.edits.release('q1'))
    // The harness restarted.
    paused = true
    act(() => void hook.result.current.edits.reserve('q1'))
    reservation.resolve(true)
    await flush()
    expect(send).not.toHaveBeenCalled()
    expect(hook.result.current.edits.held.has('q1')).toBe(true)
  })

  it('a message that could not be taken out can be edited once it is paused', async () => {
    let paused = false
    const { hook } = setup({
      removeQueued: async () => {
        throw new Error('connection lost')
      },
      listQueued: async () => [{ id: 'q1' }],
      isPaused: () => paused,
    })
    let browsed: boolean | undefined
    const browse = () =>
      act(async () => {
        browsed = await hook.result.current.edits.reserve('q1')
      })
    await browse()
    expect(browsed).toBe(false)
    paused = true
    await browse()
    expect(browsed).toBe(true)
    expect(hook.result.current.edits.held.has('q1')).toBe(true)
  })

  it('browsing back in before the reservation answers keeps the message', async () => {
    // ↑, ↓, ↑ faster than the harness answers: one request, nothing sent,
    // and the message is still the composer's to edit.
    const reservation = deferred<boolean>()
    const removeQueued = vi.fn().mockReturnValue(reservation.promise)
    const { hook, send, warn } = setup({ removeQueued })
    act(() => void hook.result.current.edits.reserve('q1'))
    act(() => hook.result.current.edits.release('q1'))
    act(() => void hook.result.current.edits.reserve('q1'))
    reservation.resolve(true)
    await flush()
    expect(removeQueued).toHaveBeenCalledTimes(1)
    expect(send).not.toHaveBeenCalled()
    expect(warn).not.toHaveBeenCalled()
    expect(hook.result.current.drafts).toEqual([queued])
    expect(hook.result.current.edits.held.has('q1')).toBe(true)
    act(() =>
      hook.result.current.edits.edit('q1', { text: 'edited', attachments: [] }),
    )
    await flush()
    expect(send).toHaveBeenCalledTimes(1)
    expect(send).toHaveBeenCalledWith(
      { text: 'edited', attachments: [] },
      'edit',
      'q1',
    )
    expect(hook.result.current.drafts).toEqual([])
    expect(hook.result.current.edits.held.size).toBe(0)
  })

  it('releases an adopted reservation once, after the last browse away', async () => {
    // ↑, ↓, ↑, ↓ before the answer: the original goes back exactly once.
    const reservation = deferred<boolean>()
    const removeQueued = vi.fn().mockReturnValue(reservation.promise)
    const { hook, send } = setup({ removeQueued })
    act(() => void hook.result.current.edits.reserve('q1'))
    act(() => hook.result.current.edits.release('q1'))
    act(() => void hook.result.current.edits.reserve('q1'))
    act(() => hook.result.current.edits.release('q1'))
    reservation.resolve(true)
    await flush()
    expect(removeQueued).toHaveBeenCalledTimes(1)
    expect(send).toHaveBeenCalledTimes(1)
    expect(send).toHaveBeenCalledWith(
      { text: 'original ask', attachments: [] },
      'original',
      'q1',
    )
    expect(hook.result.current.drafts).toEqual([])
    expect(hook.result.current.edits.held.size).toBe(0)
  })

  it('lets go of a re-browsed message whose reservation answers false', async () => {
    const reservation = deferred<boolean>()
    const removeQueued = vi.fn().mockReturnValue(reservation.promise)
    const { hook, send, warn } = setup({ removeQueued })
    act(() => void hook.result.current.edits.reserve('q1'))
    act(() => hook.result.current.edits.release('q1'))
    let adopted: boolean | undefined
    act(() => {
      void hook.result.current.edits.reserve('q1').then((r) => {
        adopted = r
      })
    })
    reservation.resolve(false)
    await flush()
    expect(adopted).toBe(false)
    expect(removeQueued).toHaveBeenCalledTimes(1)
    expect(warn).toHaveBeenCalledTimes(1)
    expect(send).not.toHaveBeenCalled()
    // Delivered already: its row stays until the transcript row lands.
    expect(hook.result.current.drafts).toEqual([queued])
    expect(hook.result.current.edits.held.size).toBe(0)
  })

  it('moves an abandoned edit into the draft instead of losing it', async () => {
    const { hook, send, keepAsDraft } = setup({
      removeQueued: async () => true,
    })
    act(() => void hook.result.current.edits.reserve('q1'))
    await flush()
    act(() =>
      hook.result.current.edits.abandon('q1', {
        text: 'half typed',
        attachments: [],
      }),
    )
    await flush()
    expect(send).not.toHaveBeenCalled()
    expect(keepAsDraft).toHaveBeenCalledWith(
      'c1',
      { text: 'half typed', attachments: [] },
      'edit',
    )
    expect(hook.result.current.edits.held.size).toBe(0)
  })

  it.each([
    ['unchanged', 'original ask', 0],
    ['emptied', '', 0],
    ['changed', 'edited ask', 1],
  ])(
    'a delivered message, %s, with its answer lost',
    async (_how, text, kept) => {
      const { hook, send, keepAsDraft } = setup({
        removeQueued: async () => {
          throw new Error('connection lost')
        },
      })
      act(() => void hook.result.current.edits.reserve('q1'))
      await flush()
      act(() =>
        hook.result.current.edits.abandon(
          'q1',
          { text, attachments: [] },
          true,
        ),
      )
      await flush()
      expect(keepAsDraft).toHaveBeenCalledTimes(kept)
      expect(send).not.toHaveBeenCalled()
      expect(hook.result.current.edits.held.size).toBe(0)
    },
  )
  it('leaves an abandoned message alone when it was never taken back', async () => {
    const { hook, keepAsDraft } = setup({ removeQueued: async () => false })
    act(() => void hook.result.current.edits.reserve('q1'))
    await flush()
    expect(hook.result.current.edits.held.size).toBe(0)
    act(() =>
      hook.result.current.edits.abandon('q1', {
        text: 'original ask',
        attachments: [],
      }),
    )
    await flush()
    expect(keepAsDraft).not.toHaveBeenCalled()
  })

  it('keeps a changed edit when leaving races a reservation that fails', async () => {
    // Edited, then switched chats before unqueue answered "already gone":
    // the original still delivers, and the edit lands in the draft.
    const reservation = deferred<boolean>()
    const { hook, send, keepAsDraft } = setup({
      removeQueued: () => reservation.promise,
    })
    act(() => void hook.result.current.edits.reserve('q1'))
    act(() =>
      hook.result.current.edits.abandon('q1', {
        text: 'edited ask',
        attachments: [],
      }),
    )
    reservation.resolve(false)
    await flush()
    expect(send).not.toHaveBeenCalled()
    expect(keepAsDraft).toHaveBeenCalledWith(
      'c1',
      { text: 'edited ask', attachments: [] },
      'edit',
    )
    expect(hook.result.current.drafts).toEqual([queued])
  })

  it('never resends an original whose unqueue answer was lost', async () => {
    // The call rejected and the queue no longer lists the message: it may
    // have been removed, so it is kept as a draft rather than sent again.
    const { hook, send, keepAsDraft, warn } = setup({
      removeQueued: async () => {
        throw new Error('timeout')
      },
      listQueued: async () => [],
    })
    let reserved: boolean | undefined
    act(() => {
      void hook.result.current.edits.reserve('q1').then((r) => {
        reserved = r
      })
    })
    await flush()
    expect(reserved).toBe(true)
    expect(warn).toHaveBeenCalledTimes(1)
    act(() => hook.result.current.edits.release('q1'))
    await flush()
    expect(send).not.toHaveBeenCalled()
    expect(keepAsDraft).toHaveBeenCalledWith(
      'c1',
      { text: 'original ask', attachments: [] },
      'original',
    )
    expect(hook.result.current.drafts).toEqual([])
    expect(hook.result.current.edits.held.size).toBe(0)
  })

  it('lets a failed unqueue the queue still lists be delivered as queued', async () => {
    const { hook, send, keepAsDraft } = setup({
      removeQueued: async () => {
        throw new Error('timeout')
      },
      listQueued: async () => [{ id: 'q1' }],
    })
    let reserved: boolean | undefined
    act(() => {
      void hook.result.current.edits.reserve('q1').then((r) => {
        reserved = r
      })
    })
    await flush()
    expect(reserved).toBe(false)
    expect(hook.result.current.edits.held.size).toBe(0)
    expect(send).not.toHaveBeenCalled()
    expect(keepAsDraft).not.toHaveBeenCalled()
  })

  it('an earlier attempt settling late never clears a newer hold', async () => {
    // Enter on a browsed message, then ↑ back into the same row before the
    // first reservation answers: only the newest browse may let go.
    const first = deferred<boolean>()
    const second = deferred<boolean>()
    const removeQueued = vi
      .fn()
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(second.promise)
    const { hook } = setup({ removeQueued })
    act(() => void hook.result.current.edits.reserve('q1'))
    act(() =>
      hook.result.current.edits.edit('q1', { text: 'edited', attachments: [] }),
    )
    act(() => void hook.result.current.edits.reserve('q1'))
    first.resolve(true)
    await flush()
    expect(hook.result.current.edits.held.has('q1')).toBe(true)
    second.resolve(false)
    await flush()
    expect(hook.result.current.edits.held.size).toBe(0)
  })

  it('a release that crosses a Stop goes to the draft, not out', async () => {
    // ↑, ↓, then Stop before unqueue answers: no new turn starts.
    const reservation = deferred<boolean>()
    const { hook, send, keepAsDraft } = setup({
      removeQueued: () => reservation.promise,
    })
    act(() => void hook.result.current.edits.reserve('q1'))
    act(() => hook.result.current.edits.release('q1'))
    act(() => hook.result.current.edits.stopped())
    reservation.resolve(true)
    await flush()
    expect(send).not.toHaveBeenCalled()
    expect(keepAsDraft).toHaveBeenCalledWith(
      'c1',
      { text: 'original ask', attachments: [] },
      'original',
    )
    expect(hook.result.current.edits.held.size).toBe(0)
  })

  it('an edit whose Enter came before a Stop goes to the draft, not out', async () => {
    const reservation = deferred<boolean>()
    const { hook, send, keepAsDraft } = setup({
      removeQueued: () => reservation.promise,
    })
    act(() => void hook.result.current.edits.reserve('q1'))
    act(() =>
      hook.result.current.edits.edit('q1', { text: 'edited', attachments: [] }),
    )
    act(() => hook.result.current.edits.stopped())
    reservation.resolve(true)
    await flush()
    expect(send).not.toHaveBeenCalled()
    expect(keepAsDraft).toHaveBeenCalledWith(
      'c1',
      { text: 'edited', attachments: [] },
      'edit',
    )
  })

  it('an edit sent after a Stop goes out', async () => {
    const { hook, send } = setup({ removeQueued: async () => true })
    act(() => void hook.result.current.edits.reserve('q1'))
    await flush()
    act(() => hook.result.current.edits.stopped())
    act(() =>
      hook.result.current.edits.edit('q1', { text: 'edited', attachments: [] }),
    )
    await flush()
    expect(send).toHaveBeenCalledWith(
      { text: 'edited', attachments: [] },
      'edit',
      'q1',
    )
  })
})

describe('with a harness that holds a message while it is edited', () => {
  const edited = { text: 'edited', attachments: [] }
  function held(more: Partial<Parameters<typeof setup>[0]> = {}) {
    const holdQueued = vi.fn(async (_c: string, _id: string, on: boolean) => on)
    const removeQueued = vi.fn(async () => true)
    const editPaused = vi.fn(async () => true)
    const all = setup({ holdQueued, removeQueued, editPaused, ...more })
    const edits = () => all.hook.result.current.edits
    return { ...all, holdQueued, removeQueued, editPaused, edits }
  }

  it('saves the edit in its place and lets it go on', async () => {
    const t = held()
    act(() => void t.edits().reserve('q1'))
    await flush()
    act(() => t.edits().edit('q1', edited))
    await flush()
    expect(t.editPaused).toHaveBeenCalledExactlyOnceWith('c1', 'q1', edited)
    expect(t.holdQueued.mock.calls).toEqual([
      ['c1', 'q1', true],
      ['c1', 'q1', false],
    ])
    expect(t.removeQueued).not.toHaveBeenCalled()
    expect(t.send).not.toHaveBeenCalled()
    expect(t.edits().held.size).toBe(0)
  })

  it('lets an unchanged one go on, and holds it again only after that', async () => {
    const gone = deferred<boolean>()
    const holdQueued = vi.fn((_c: string, _id: string, on: boolean) =>
      on ? Promise.resolve(true) : gone.promise,
    )
    const t = held({ holdQueued })
    act(() => void t.edits().reserve('q1'))
    await flush()
    act(() => t.edits().release('q1'))
    await flush()
    act(() => void t.edits().reserve('q1'))
    await flush()
    expect(holdQueued).toHaveBeenCalledTimes(2)
    await act(async () => gone.resolve(false))
    expect(holdQueued).toHaveBeenLastCalledWith('c1', 'q1', true)
    expect(t.removeQueued).not.toHaveBeenCalled()
    expect(t.hook.result.current.drafts).toEqual([queued])
  })

  it('takes it out for an edit that cannot be saved in its place', async () => {
    const t = held({ editPaused: () => undefined })
    act(() => void t.edits().reserve('q1'))
    await flush()
    act(() => t.edits().edit('q1', edited))
    await flush()
    expect(t.removeQueued).toHaveBeenCalledOnce()
    expect(t.send).toHaveBeenCalledExactlyOnceWith(edited, 'edit', 'q1')
  })

  it('lets one go on that is not changed in place, with the edit in the draft', async () => {
    const t = held({ editPaused: async () => false })
    act(() => void t.edits().reserve('q1'))
    await flush()
    act(() => t.edits().edit('q1', edited))
    await flush()
    expect(t.keepAsDraft).toHaveBeenCalledExactlyOnceWith('c1', edited, 'edit')
    expect(t.holdQueued).toHaveBeenLastCalledWith('c1', 'q1', false)
    expect(t.send).not.toHaveBeenCalled()
  })

  it('leaves it paused, with the edit in the draft, when nobody can tell', async () => {
    const t = held({ editPaused: () => Promise.reject(new Error('away')) })
    act(() => void t.edits().reserve('q1'))
    await flush()
    act(() => t.edits().edit('q1', edited))
    await flush()
    expect(t.keepAsDraft).toHaveBeenCalledExactlyOnceWith(
      'c1',
      edited,
      'unsure',
    )
    expect(t.holdQueued).toHaveBeenCalledOnce()
  })

  it('a composer that goes away lets it go on, or takes a change along', async () => {
    const t = held()
    act(() => void t.edits().reserve('q1'))
    await flush()
    act(() =>
      t.edits().abandon('q1', { text: 'original ask', attachments: [] }),
    )
    await flush()
    expect(t.holdQueued).toHaveBeenLastCalledWith('c1', 'q1', false)
    expect(t.keepAsDraft).not.toHaveBeenCalled()

    act(() => void t.edits().reserve('q1'))
    await flush()
    act(() => t.edits().abandon('q1', edited))
    await flush()
    expect(t.removeQueued).toHaveBeenCalledOnce()
    expect(t.keepAsDraft).toHaveBeenCalledExactlyOnceWith('c1', edited, 'edit')
  })

  it('leaves it in the queue when nobody can tell whether it is held', async () => {
    const holdQueued = vi.fn(async () => {
      throw new Error('away')
    })
    const t = held({ holdQueued })
    let reserved: boolean | undefined
    act(
      () =>
        void t
          .edits()
          .reserve('q1')
          .then((yes) => (reserved = yes)),
    )
    await flush()
    expect(reserved).toBe(false)
    expect(t.warn).toHaveBeenCalledOnce()
    // The hold may have landed: it is given up again.
    expect(holdQueued).toHaveBeenLastCalledWith('c1', 'q1', false)
    expect(t.removeQueued).not.toHaveBeenCalled()
    expect(t.hook.result.current.drafts).toEqual([queued])
  })

  it('asks again at the next Edit after a hold that nobody answered', async () => {
    const holdQueued = vi
      .fn<(cid: string, id: string, held: boolean) => Promise<boolean>>()
      .mockRejectedValueOnce(new Error('timeout'))
      .mockResolvedValue(true)
    const t = held({ holdQueued })
    const answers: boolean[] = []
    for (const answer of [false, true]) {
      act(
        () =>
          void t
            .edits()
            .reserve('q1')
            .then((yes) => answers.push(yes)),
      )
      await flush()
      expect(answers.at(-1)).toBe(answer)
    }
    // The hold that may have arrived is let go before the new one goes out.
    expect(holdQueued.mock.calls.map(([, , held]) => held)).toEqual([
      true,
      false,
      true,
    ])
  })

  it('never lets go of one that was paused before', async () => {
    const t = held({ isPaused: () => true })
    act(() => void t.edits().reserve('q1'))
    act(() => t.edits().release('q1'))
    await flush()
    act(() => void t.edits().reserve('q1'))
    act(() => t.edits().edit('q1', edited))
    await flush()
    expect(t.editPaused).toHaveBeenCalledOnce()
    expect(t.holdQueued).not.toHaveBeenCalled()
    expect(t.removeQueued).not.toHaveBeenCalled()
    expect(t.send).not.toHaveBeenCalled()
  })

  it('lets its own go on, although the harness shows it as held', async () => {
    let shown = false
    const t = held({ isPaused: () => shown })
    act(() => void t.edits().reserve('q1'))
    await flush()
    shown = true
    act(() => t.edits().edit('q1', edited))
    await flush()
    expect(t.holdQueued).toHaveBeenLastCalledWith('c1', 'q1', false)
  })

  it('a save that lands late does not let go of one opened again', async () => {
    const save = deferred<boolean>()
    const t = held({ editPaused: () => save.promise })
    act(() => void t.edits().reserve('q1'))
    await flush()
    act(() => t.edits().edit('q1', edited))
    await flush()
    act(() => void t.edits().reserve('q1'))
    await act(async () => save.resolve(true))
    expect(t.holdQueued.mock.calls.map(([, , on]) => on)).toEqual([true, true])
    act(() => t.edits().release('q1'))
    await flush()
    expect(t.holdQueued).toHaveBeenLastCalledWith('c1', 'q1', false)
  })

  it('takes it out when it cannot be held, and loses it to no early end', async () => {
    const t = held({ holdQueued: async () => false })
    act(() => void t.edits().reserve('q1'))
    await flush()
    expect(t.removeQueued).toHaveBeenCalledOnce()
    // Its row is gone from the queue, which looks as if it had been delivered.
    act(() =>
      t.edits().abandon('q1', { text: 'original ask', attachments: [] }, true),
    )
    await flush()
    expect(t.keepAsDraft).toHaveBeenCalledExactlyOnceWith(
      'c1',
      { text: 'original ask', attachments: [] },
      'edit',
    )
  })
})

// Prevents: an edit opened again after a reload that is nowhere, because its message had
// left the queue by then and nobody knew any more how it read.
it('an edit opened again is kept when its message cannot be held', async () => {
  const { hook, keepAsDraft, drafted } = setup({
    removeQueued: async () => false,
  })
  const changed = { text: 'And the pears', attachments: [] }
  await act(async () => void (await hook.result.current.edits.reserve('gone')))
  await act(async () => hook.result.current.edits.abandon('gone', changed))
  expect(keepAsDraft).not.toHaveBeenCalled()
  await act(async () =>
    hook.result.current.edits.abandon('gone', changed, false, true),
  )
  expect(keepAsDraft).toHaveBeenCalledExactlyOnceWith('c1', changed, 'edit')
  expect(drafted).toEqual(['gone'])
})
