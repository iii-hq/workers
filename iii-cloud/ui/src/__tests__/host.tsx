import type { Host } from '@iii-dev/console-ui'
import { afterEach, expect, vi } from 'vitest'
import type { Status } from '../types'
import { unfit } from './schema'

export type Call = { id: string; payload: Record<string, unknown> | undefined }

const READ_EVERYWHERE = [
  'iii-cloud::alerts',
  'control-plane::attention::list',
  'iii-cloud::project::status',
  'iii-cloud::project::checkout',
]

/** What the worker would have refused of a test's calls: the page may keep quiet about a refusal, and a test may not. */
const refused: string[] = []
afterEach(() => expect(refused.splice(0)).toEqual([]))

/** A fake host: `iii.call` answers `status` from the fixture (or a function, read on every call) and records every call. */
export function fakeHost(
  status: Status | ((payload: Record<string, unknown>) => Status),
  answers: Record<string, unknown | ((p: Record<string, unknown>) => unknown)> = {},
) {
  const calls: Call[] = []
  const handlers = new Map<string, (e: unknown) => void>()
  const observed: { source: unknown; target: string }[] = []
  const compose = vi.fn()
  const open = vi.fn()
  const host = {
    iii: {
      browserId: 'console-test',
      call: vi.fn(async (id: string, payload?: Record<string, unknown>) => {
        // A key with `_` in front says who calls (`_screen`): the worker takes it off before it reads the input.
        const input = Object.fromEntries(Object.entries(payload ?? {}).filter(([k]) => !k.startsWith('_')))
        refused.push(...unfit(id, 'request_schema', input))
        const asked = payload && '_screen' in payload ? input : payload
        // Every page reads the alerts, what waits in Needs you and the folder: a suite that gave no answer for them did not ask.
        if (!READ_EVERYWHERE.includes(id) || id in answers) calls.push({ id, payload: asked })
        if (id === 'iii-cloud::status') return typeof status === 'function' ? status(payload ?? {}) : status
        const a = answers[id]
        if (a instanceof Error) throw a
        return typeof a === 'function' ? a(asked ?? {}) : (a ?? {})
      }),
      on: vi.fn((id: string, h: (e: unknown) => void) => {
        handlers.set(`${id}::console-test`, h)
        return () => handlers.delete(`${id}::console-test`)
      }),
      observe: vi.fn((source: unknown, target: string) => {
        observed.push({ source, target })
        return () => undefined
      }),
    },
    components: {} as Record<string, unknown>,
    pages: { register: vi.fn() },
    functionCalls: { register: vi.fn() },
    configForms: { register: vi.fn() },
    commands: { register: vi.fn() },
    panels: { open },
    chat: { compose },
  } as unknown as Host
  return { host, calls, handlers, observed, compose, open, called: vi.mocked(host.iii.call) }
}

/** What the worker's `on-stream` / `on-log` reach the page as: the observer the page opened for its follow gets the event. */
export function push(
  h: ReturnType<typeof fakeHost>,
  fn: 'stream' | 'logs',
  match: Record<string, unknown>,
  event: Record<string, unknown>,
) {
  const follows = h.calls.filter((c) => c.id === `iii-cloud::${fn}::follow`)
  const mine = follows.filter((c) => Object.entries(match).every(([k, v]) => c.payload?.[k] === v)).at(-1)
  if (!mine)
    throw new Error(
      `no ${fn} follow for ${JSON.stringify(match)}; have ${JSON.stringify(follows.map((f) => f.payload))}`,
    )
  const id = String(mine.payload?.follow_id)
  const handler = h.handlers.get(`iii::iii-cloud-ui::${fn}::${id}::console-test`)
  if (!handler) throw new Error(`the page does not listen to follow ${id}`)
  handler({ follow_id: id, environment_id: mine.payload?.environment_id, ...match, ...event })
}
