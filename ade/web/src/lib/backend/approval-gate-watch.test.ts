import { beforeEach, expect, it, vi } from 'vitest'
import { watchApprovalGateEntry } from './approval-gate-watch'

const engine = vi.hoisted(() => ({
  observed: [] as { function_id: string; filters?: unknown }[],
  tell: null as ((event: unknown) => void) | null,
  connection: null as ((state: string) => void) | null,
  away: false,
}))

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'browser',
    call: async () => {
      if (engine.away) throw new Error('the engine is away')
      return { id: 'my-gate' }
    },
    on: (_: string, handler: (event: unknown) => void) => {
      engine.tell = handler
      return () => {
        engine.tell = null
      }
    },
    observe: (source: { function_id: string }) => {
      engine.observed.push(source)
      return () => {
        engine.observed = engine.observed.filter((item) => item !== source)
      }
    },
    addConnectionStateListener: (handler: (state: string) => void) => {
      engine.connection = handler
      return () => {
        engine.connection = null
      }
    },
  }),
}))

const settle = () => new Promise((resolve) => setTimeout(resolve))

async function watching() {
  const onChange = vi.fn()
  const stop = watchApprovalGateEntry(onChange)
  await settle()
  // Once it listens, for what was written before.
  expect(onChange).toHaveBeenCalledTimes(1)
  onChange.mockClear()
  return { onChange, stop }
}

beforeEach(() => {
  engine.observed = []
  engine.tell = null
  engine.connection = null
  engine.away = false
})

it('tells of every write of the gate entry, and of no other', async () => {
  const { onChange } = await watching()
  engine.tell?.({ id: 'judge', event_type: 'configuration:updated' })
  engine.tell?.(null)
  await settle()
  expect(onChange).not.toHaveBeenCalled()
  engine.tell?.({ id: 'my-gate', event_type: 'configuration:updated' })
  await settle()
  expect(onChange).toHaveBeenCalledTimes(1)
})

it('names no entry in its filters: that would hold back its expiry', async () => {
  await watching()
  expect(engine.observed).toEqual([
    {
      function_id: 'configuration::on-updated',
      filters: {
        'input.event_type': {
          $in: ['configuration:registered', 'configuration:updated'],
        },
      },
    },
  ])
})

it('tells once after a reconnect, for what was missed', async () => {
  const { onChange } = await watching()
  engine.connection?.('connected')
  expect(onChange).not.toHaveBeenCalled()
  engine.connection?.('reconnecting')
  engine.connection?.('connected')
  expect(onChange).toHaveBeenCalledTimes(1)
})

it('leaves nothing behind, also when it ends before it listens', async () => {
  const { stop } = await watching()
  stop()
  expect(engine.observed).toEqual([])
  expect(engine.tell).toBeNull()
  expect(engine.connection).toBeNull()

  const early = vi.fn()
  watchApprovalGateEntry(early)()
  await settle()
  expect(early).not.toHaveBeenCalled()
  expect(engine.observed).toEqual([])
  expect(engine.connection).toBeNull()
})

it("listens although nobody says which entry is the gate's, and asks again", async () => {
  engine.away = true
  const { onChange } = await watching()
  engine.tell?.({ id: 'judge', event_type: 'configuration:updated' })
  await settle()
  expect(onChange).toHaveBeenCalledTimes(1)
  engine.away = false
  engine.tell?.({ id: 'judge', event_type: 'configuration:updated' })
  await settle()
  expect(onChange).toHaveBeenCalledTimes(1)
})
