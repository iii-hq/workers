import { beforeEach, describe, expect, it, vi } from 'vitest'
import { engineReturned } from '@/lib/engine-return'
import { getIiiClient } from '@/lib/iii-client'
import { realBackend } from './real'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

const waits = (id: string) => ({
  session_id: 's',
  function_call_id: id,
  function_id: 'shell::exec',
  pending_at: 1,
  arguments_excerpt: {},
})

describe('approval cards after a break in the connection', () => {
  const call = vi.fn()
  const handlers = new Map<string, (event: unknown) => void>()
  const seen: string[] = []
  let stop: () => void

  beforeEach(async () => {
    seen.length = 0
    handlers.clear()
    call.mockReset().mockResolvedValue({ pending: [waits('a'), waits('b')] })
    vi.mocked(getIiiClient).mockResolvedValue({
      browserId: 'b',
      call,
      on: (id: string, handler: (event: unknown) => void) => {
        handlers.set(id, handler)
        return () => handlers.delete(id)
      },
      observe: () => () => {},
    } as never)
    stop =
      realBackend.watchApprovals?.({ sessionId: 's' } as never, (event) =>
        seen.push(
          `${event.kind} ${(event as { functionCallId?: string }).functionCallId}`,
        ),
      ) ?? (() => {})
    await vi.waitFor(() => expect(seen).toHaveLength(2))
    seen.length = 0
  })

  it('retries a timed out list and stops with the watcher', async () => {
    vi.useFakeTimers()
    try {
      call
        .mockRejectedValueOnce({ code: 'TIMEOUT' })
        .mockResolvedValue({ pending: [waits('c')] })
      engineReturned()
      await vi.advanceTimersByTimeAsync(1_000)
      expect(seen).toContain('fcall-start c')
      call.mockRejectedValueOnce({ code: 'TIMEOUT' })
      engineReturned()
      await vi.advanceTimersByTimeAsync(0)
      stop()
      call.mockClear()
      await vi.advanceTimersByTimeAsync(5_000)
      expect(call).not.toHaveBeenCalled()
    } finally {
      stop()
      vi.useRealTimers()
    }
  })

  it('clears what was answered elsewhere and shows what is new', async () => {
    call.mockResolvedValue({ pending: [waits('b'), waits('c')] })
    engineReturned()
    await vi.waitFor(() =>
      expect(seen).toEqual(['fcall-start c', 'fcall-approval-cleared a']),
    )
    stop()
  })

  it('ignores both the pages and the missing cards of an older read', async () => {
    let answer!: (list: unknown) => void
    call.mockReturnValueOnce(new Promise((resolve) => (answer = resolve)))
    engineReturned()
    call.mockResolvedValue({ pending: [waits('b')] })
    engineReturned()
    await vi.waitFor(() => expect(seen).toEqual(['fcall-approval-cleared a']))
    answer({ pending: [waits('a')] })
    await new Promise((resolve) => setTimeout(resolve))
    expect(seen).toEqual(['fcall-approval-cleared a'])
    stop()
  })

  it('keeps one that comes in while it reads', async () => {
    let answer: (list: unknown) => void = () => {}
    call.mockReturnValue(new Promise((resolve) => (answer = resolve)))
    engineReturned()
    handlers.get('iii::console::approval_pending_created')?.(waits('new'))
    answer({ pending: [waits('a'), waits('b')] })
    await new Promise((resolve) => setTimeout(resolve))
    expect(seen).toEqual(['fcall-start new'])
    stop()
  })

  it('reads every page before it takes a card away', async () => {
    call.mockImplementation(async (_id, { cursor }: { cursor?: string }) =>
      cursor
        ? { pending: [waits('b')] }
        : { pending: [waits('a')], next_cursor: 'more' },
    )
    engineReturned()
    await vi.waitFor(() => expect(call).toHaveBeenCalledTimes(3))
    await new Promise((resolve) => setTimeout(resolve))
    expect(seen).toEqual([])
    stop()
  })

  it('keeps one that is asked for anew while it reads', async () => {
    let answer: (list: unknown) => void = () => {}
    call.mockReturnValue(new Promise((resolve) => (answer = resolve)))
    engineReturned()
    handlers.get('iii::console::approval_pending_created')?.({
      ...waits('a'),
      pending_at: 2,
    })
    answer({ pending: [waits('b')] })
    await new Promise((resolve) => setTimeout(resolve))
    expect(seen).not.toContain('fcall-approval-cleared a')
    stop()
  })

  it('brings none back that is answered while it reads', async () => {
    let answer: (list: unknown) => void = () => {}
    call.mockReturnValue(new Promise((resolve) => (answer = resolve)))
    engineReturned()
    handlers.get('iii::console::approval_pending_resolved')?.({
      ...waits('a'),
      outcome: 'allow',
      resolved_at: 2,
    })
    answer({ pending: [waits('a'), waits('b')] })
    await new Promise((resolve) => setTimeout(resolve))
    expect(seen).not.toContain('fcall-start a')
    stop()
  })

  it('shows the later stage of one that is told again while it reads', async () => {
    let answer: (list: unknown) => void = () => {}
    call.mockReturnValue(new Promise((resolve) => (answer = resolve)))
    engineReturned()
    const created = handlers.get('iii::console::approval_pending_created')
    // Told again, as events can be. The list has what became of it.
    created?.(waits('a'))
    // This one is asked for anew, and the list is from before that.
    created?.({ ...waits('b'), pending_at: 3 })
    const later = { ...waits('a'), kind: 'filesystem_access', pending_at: 2 }
    answer({ pending: [later, waits('b')] })
    await new Promise((resolve) => setTimeout(resolve))
    expect(seen).toEqual(['fcall-start b', 'fcall-start a'])
    stop()
  })

  it('shows what the first page has when the second one fails', async () => {
    call.mockImplementation(async (_id, { cursor }: { cursor?: string }) => {
      if (cursor) throw new Error('away')
      return { pending: [waits('c')], next_cursor: 'more' }
    })
    engineReturned()
    await new Promise((resolve) => setTimeout(resolve))
    expect(seen).toEqual(['fcall-start c'])
    stop()
  })

  it('keeps its cards when the read fails', async () => {
    call.mockRejectedValue(new Error('away'))
    engineReturned()
    await new Promise((resolve) => setTimeout(resolve))
    expect(seen).toEqual([])
    stop()
  })
})
