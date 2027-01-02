import { describe, expect, it, vi } from 'vitest'
import { connectionLostError, engineReturned } from '@/lib/engine-return'
import type { Accepted, OperationSnapshot } from './compose-api'
import {
  followOperation,
  newOperationId,
  type ProgressEvent,
} from './follow-operation'

/** A bus that records observers and lets a test deliver progress events. */
function bus() {
  const log: string[] = []
  const handlers = new Map<string, (payload: unknown) => void>()
  const observers = new Map<number, { target: string; operationId: string }>()
  let next = 0
  const iii = {
    browserId: 'console-test',
    on: vi.fn((id: string, handler: (payload: never) => void) => {
      log.push(`on ${id}`)
      handlers.set(id, handler as (payload: unknown) => void)
      return () => {
        log.push(`off ${id}`)
        handlers.delete(id)
      }
    }),
    observe: vi.fn(
      (
        source: {
          function_id: string
          filters: { 'input.operation_id': { $eq: string } }
        },
        target: string,
      ) => {
        const operationId = source.filters['input.operation_id'].$eq
        log.push(`observe ${source.function_id} ${operationId}`)
        const key = ++next
        observers.set(key, { target, operationId })
        return () => {
          log.push(`dispose ${operationId}`)
          observers.delete(key)
        }
      },
    ),
  }
  const emit = (event: Partial<ProgressEvent> & { operation_id: string }) => {
    for (const { target, operationId } of observers.values()) {
      if (operationId !== event.operation_id) continue
      const handler = handlers.get(target.slice(0, -'::console-test'.length))
      handler?.({
        sequence: 1,
        phase: 'starting',
        detail: '',
        terminal: false,
        ...event,
      })
    }
  }
  return { iii, log, emit, observers, handlers }
}

const snapshot = (
  operation_id: string,
  patch: Partial<OperationSnapshot> = {},
): OperationSnapshot => ({
  operation_id,
  status: 'running',
  phase: 'resolving',
  completed: 0,
  total: 2,
  last_sequence: 1,
  last_event: { detail: 'resolving dependency trees', phase: 'resolving' },
  ...patch,
})

const accepted = (operation_id: string): Accepted => ({
  operation_id,
  requested: 1,
  status: 'accepted',
})

const flush = () => new Promise((resolve) => setTimeout(resolve, 0))

describe('followOperation', () => {
  it('chooses a compose operation id', () => {
    expect(newOperationId()).toMatch(/^compose:[0-9a-f-]{36}$/)
  })

  it('observes the progress before the mutation is submitted, under the id it passes', async () => {
    const { iii, log, emit } = bus()
    const start = vi.fn(async (id: string) => {
      log.push(`start ${id}`)
      return accepted(id)
    })
    const read = vi.fn(async (id: string) => snapshot(id))
    const done = followOperation({ iii, start, read, operationId: 'compose:a' })
    await flush()
    expect(log.slice(0, 3)).toEqual([
      expect.stringMatching(/^on iii::console::workers::operation::\d+$/),
      'observe compose::on-operation-progress compose:a',
      'start compose:a',
    ])
    expect(read).toHaveBeenCalledTimes(1)
    read.mockResolvedValueOnce(
      snapshot('compose:a', { status: 'succeeded', phase: 'complete' }),
    )
    emit({
      operation_id: 'compose:a',
      sequence: 9,
      phase: 'complete',
      detail: 'done',
      terminal: true,
    })
    await expect(done).resolves.toMatchObject({ status: 'succeeded' })
    expect(read).toHaveBeenCalledTimes(2)
    expect(log.slice(-2)).toEqual([
      'dispose compose:a',
      expect.stringMatching(/^off /),
    ])
  })

  it('finds an operation that ended while the connection was gone', async () => {
    const { iii, handlers } = bus()
    const read = vi.fn(async (id: string) => snapshot(id))
    const start = async (id: string) => accepted(id)
    const done = followOperation({ iii, start, read, operationId: 'compose:a' })
    await flush()
    engineReturned()
    await flush()
    expect(handlers.size).toBe(1)
    read.mockResolvedValue(snapshot('compose:a', { status: 'succeeded' }))
    engineReturned()
    await expect(done).resolves.toMatchObject({ status: 'succeeded' })
    expect(handlers.size).toBe(0)
  })

  it('retries a timed out recovery read without starting the operation again', async () => {
    const { iii } = bus()
    const start = vi.fn(async (id: string) => accepted(id))
    const read = vi.fn(async (id: string) => snapshot(id))
    const done = followOperation({ iii, start, read, operationId: 'compose:a' })
    await flush()
    vi.useFakeTimers()
    try {
      read.mockRejectedValueOnce({ code: 'TIMEOUT' })
      read.mockResolvedValue(snapshot('compose:a', { status: 'succeeded' }))
      engineReturned()
      await vi.advanceTimersByTimeAsync(1_000)
      expect(read).toHaveBeenCalledTimes(3)
      await expect(done).resolves.toMatchObject({ status: 'succeeded' })
      expect(start).toHaveBeenCalledOnce()
    } finally {
      vi.useRealTimers()
    }
  })

  it('reports a refusal on return and releases the observer', async () => {
    const { iii, observers } = bus()
    const read = vi.fn(async (id: string) => snapshot(id))
    const done = followOperation({
      iii,
      start: async (id) => accepted(id),
      read,
    })
    await flush()
    read.mockRejectedValueOnce({ code: 'FORBIDDEN' })
    engineReturned()
    await expect(done).rejects.toMatchObject({ code: 'FORBIDDEN' })
    expect(observers.size).toBe(0)
  })

  it('takes the end it finds on return while the final read still waits', async () => {
    const { iii, emit } = bus()
    const read = vi.fn(async (id: string) => snapshot(id))
    const start = async (id: string) => accepted(id)
    const done = followOperation({ iii, start, read, operationId: 'compose:a' })
    await flush()
    read.mockReturnValueOnce(new Promise(() => {}))
    emit({ operation_id: 'compose:a', sequence: 9, terminal: true })
    read.mockResolvedValue(snapshot('compose:a', { status: 'succeeded' }))
    engineReturned()
    await expect(done).resolves.toMatchObject({ status: 'succeeded' })
  })

  it('follows an operation whose start was answered to the lost connection', async () => {
    const { iii, emit } = bus()
    const read = vi.fn(async (id: string) => snapshot(id))
    const start = () => Promise.reject(connectionLostError())
    const done = followOperation({ iii, start, read, operationId: 'compose:a' })
    await flush()
    read.mockResolvedValue(snapshot('compose:a', { status: 'succeeded' }))
    emit({ operation_id: 'compose:a', sequence: 9, terminal: true })
    await expect(done).resolves.toMatchObject({ status: 'succeeded' })
  })

  it('settles from the catch-up read when the operation ended before the observer was active', async () => {
    const { iii, observers, handlers } = bus()
    const read = vi.fn(async (id: string) =>
      snapshot(id, {
        status: 'failed',
        last_event: { detail: 'no build', phase: 'complete' },
      }),
    )
    const outcome = await followOperation({
      iii,
      start: async (id) => accepted(id),
      read,
      operationId: 'compose:b',
    })
    expect(outcome).toMatchObject({
      status: 'failed',
      last_event: { detail: 'no build' },
    })
    expect(read).toHaveBeenCalledTimes(1)
    expect(observers.size).toBe(0)
    expect(handlers.size).toBe(0)
  })

  it('reports each progress event while it runs, and ignores stale or foreign ones', async () => {
    const { iii, emit } = bus()
    const seen: string[] = []
    const read = vi.fn(async (id: string) => snapshot(id))
    const done = followOperation({
      iii,
      start: async (id) => accepted(id),
      read,
      operationId: 'compose:c',
      onProgress: (progress) =>
        seen.push(progress.last_event?.detail ?? progress.phase),
    })
    await flush()
    emit({
      operation_id: 'compose:c',
      sequence: 2,
      phase: 'starting',
      detail: 'starting worker',
      container: 'todo',
    })
    emit({
      operation_id: 'compose:c',
      sequence: 2,
      phase: 'starting',
      detail: 'duplicate',
    })
    emit({ operation_id: 'compose:other', sequence: 3, detail: 'not mine' })
    expect(seen).toEqual([
      'accepted',
      'resolving dependency trees',
      'starting worker',
    ])
    read.mockResolvedValueOnce(snapshot('compose:c', { status: 'cancelled' }))
    emit({
      operation_id: 'compose:c',
      sequence: 4,
      phase: 'complete',
      detail: 'operation cancelled',
      terminal: true,
    })
    await expect(done).resolves.toMatchObject({ status: 'cancelled' })
  })

  it('ignores a late refusal for the requested id after rebinding', async () => {
    const { iii, emit } = bus()
    const read = vi.fn(async (id: string) => snapshot(id))
    let reject!: (error: unknown) => void
    read.mockReturnValueOnce(
      new Promise((_, fail) => {
        reject = fail
      }),
    )
    const done = followOperation({
      iii,
      start: async () => accepted('compose:daemon'),
      read,
      operationId: 'compose:mine',
    }).catch(() => null)
    engineReturned()
    await flush()
    reject({ code: 'NOT_FOUND' })
    await flush()
    read.mockResolvedValueOnce(
      snapshot('compose:daemon', { status: 'succeeded' }),
    )
    emit({ operation_id: 'compose:daemon', sequence: 5, terminal: true })
    await expect(done).resolves.toMatchObject({ status: 'succeeded' })
  })

  it('follows the id the daemon ran it under when it differs', async () => {
    const { iii, log, emit } = bus()
    const read = vi.fn(async (id: string) => snapshot(id))
    const done = followOperation({
      iii,
      start: async () => accepted('compose:daemon'),
      read,
      operationId: 'compose:mine',
    })
    await flush()
    expect(log).toContain(
      'observe compose::on-operation-progress compose:daemon',
    )
    expect(log).toContain('dispose compose:mine')
    read.mockResolvedValueOnce(
      snapshot('compose:daemon', { status: 'succeeded' }),
    )
    emit({ operation_id: 'compose:daemon', sequence: 5, terminal: true })
    await expect(done).resolves.toMatchObject({
      operation_id: 'compose:daemon',
      status: 'succeeded',
    })
  })

  it('disposes the observer and settles with null when the page goes away', async () => {
    const { iii, observers, handlers } = bus()
    const controller = new AbortController()
    const done = followOperation({
      iii,
      start: async (id) => accepted(id),
      read: async (id) => snapshot(id),
      operationId: 'compose:d',
      signal: controller.signal,
    })
    await flush()
    expect(observers.size).toBe(1)
    controller.abort()
    await expect(done).resolves.toBeNull()
    expect(observers.size).toBe(0)
    expect(handlers.size).toBe(0)
  })

  it('disposes the observer and rejects when the submission fails', async () => {
    const { iii, observers, handlers } = bus()
    await expect(
      followOperation({
        iii,
        start: async () => {
          throw new Error('WRONG_DAEMON')
        },
        read: async (id) => snapshot(id),
      }),
    ).rejects.toThrow('WRONG_DAEMON')
    expect(observers.size).toBe(0)
    expect(handlers.size).toBe(0)
  })
})
