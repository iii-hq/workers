/**
 * A fake computer worker behind the test host: desktops with a picture that
 * changes when told to, a control lease, and a way to hold a call open (to
 * see what the app shows while it waits).
 */

import { createTestHost, type Env, HostError, type TestHost, type TestHostOptions } from '@iii-dev/native-ui/testing'
import { inject } from 'vitest'

type Json = null | boolean | number | string | Json[] | { [key: string]: Json }
type Payload = Record<string, any>

export interface FakeDesktop {
  session_id: string
  endpoint: string
  os?: string
  last_used_ms?: number
  semantic?: { supported: boolean }
  coordinates?: { supported: boolean; reason?: string }
  resizable?: boolean
  controlled?: boolean
}

export const SANDBOX: FakeDesktop = { session_id: 'c2', endpoint: 'sandbox:desktop', last_used_ms: 20, resizable: true }
export const MAC: FakeDesktop = {
  session_id: 'c1',
  endpoint: 'native',
  os: 'macos',
  last_used_ms: 10,
  semantic: { supported: true },
}
export const PC: FakeDesktop = { session_id: 'c5', endpoint: 'ws://office-pc:8000', last_used_ms: 1 }

export class FakeComputer {
  desktops: FakeDesktop[]
  seq: Record<string, number> = {}
  held: Record<string, string> = {}
  tokens = 1
  /** Answers by function id that win over the fake's own. */
  overrides: Record<string, (payload: Payload) => unknown> = {}
  readonly calls: { fn: string; payload: Payload }[] = []

  constructor(desktops: FakeDesktop[]) {
    this.desktops = desktops.map((d) => ({ ...d }))
  }

  of(fn: string): Payload[] {
    return this.calls.filter((c) => c.fn === `computer::${fn}`).map((c) => c.payload)
  }

  answers(): NonNullable<TestHostOptions['calls']> {
    const ids = [
      'sessions::list',
      'sessions::start',
      'sessions::stop',
      'screencast::start',
      'screencast::stop',
      'frame',
    ]
    ids.push('control::take', 'control::release', 'resize', 'act', 'run')
    return Object.fromEntries(
      ids.map((id) => {
        const fn = `computer::${id}`
        return [
          fn,
          (payload: Json) => {
            const p = (payload ?? {}) as Payload
            this.calls.push({ fn, payload: p })
            return this.overrides[id] ? this.overrides[id](p) : this.answer(id, p)
          },
        ]
      }),
    )
  }

  answer(id: string, p: Payload): unknown {
    const s = p.session_id
    if (s && !this.desktops.some((d) => d.session_id === s))
      throw new HostError('invocation_failed', `unknown session ${s}`)
    switch (id) {
      case 'sessions::list':
        return {
          sessions: this.desktops.map((d) => ({
            os: 'linux',
            screen: { width: 1280, height: 800 },
            created_ms: 0,
            coordinates: { supported: true },
            semantic: { supported: false },
            ...d,
            controlled: d.controlled || !!this.held[d.session_id],
          })),
        }
      case 'sessions::start':
        this.desktops.push({ ...(p.native ? MAC : SANDBOX), session_id: 'c9', last_used_ms: 99 })
        return { session_id: 'c9' }
      case 'sessions::stop':
        this.desktops = this.desktops.filter((d) => d.session_id !== s)
        return { ok: true, was_running: true }
      case 'frame': {
        const seq = this.seq[s] ?? 1
        const same = p.since_frame === seq
        return { ...(same ? {} : { frame: `PIC${seq}` }), mime: 'image/jpeg', width: 1280, height: 800, frame_seq: seq }
      }
      case 'control::take': {
        const token = this.held[s]
        if (token && token !== p.token) throw new HostError('invocation_failed', 'CONTROL_HELD: a person is in control')
        this.held[s] = token ?? `t${this.tokens++}`
        return { token: this.held[s], until_ms: 60_000, width: 1280, height: 800 }
      }
      case 'control::release':
        delete this.held[s]
        return { ok: true, was_held: true }
      case 'run':
        return { status: 'done', steps: [] }
      default:
        return { ok: true, detail: '' }
    }
  }
}

/** The host → VM entry that carries one observed call. */
const OBSERVED = 9

export const PHONE: Partial<Env> = { width: 402, height: 720, windowClass: 'compact' }
export const SIDEWAYS: Partial<Env> = { width: 874, height: 382, windowClass: 'wide' }
export const MAC_WINDOW: Partial<Env> = { width: 1368, height: 900, windowClass: 'wide' }

export interface Started {
  host: TestHost
  fake: FakeComputer
  /** The agent did `detail` on a desktop, as `computer::act` answers it. */
  acted(detail: string, session?: string): Promise<void>
  /** The screen of a desktop became another. */
  /** `print`: the picture's fingerprint; a new one each time when left out. */
  changed(session?: string, print?: string, size?: [number, number]): Promise<void>
}

export async function start(
  desktops: FakeDesktop[] = [SANDBOX, MAC, PC],
  options: { env?: Partial<Env>; ui?: TestHostOptions['ui']; storage?: Record<string, Json>; fake?: FakeComputer } = {},
): Promise<Started> {
  const fake = options.fake ?? new FakeComputer(desktops)
  const host = await createTestHost({
    bundle: inject('bundle'),
    ns: 'computer',
    calls: fake.answers() as TestHostOptions['calls'],
    env: { ...PHONE, ...options.env },
    ui: options.ui,
    storage: options.storage as TestHostOptions['storage'],
    now: Date.UTC(2026, 0, 2, 9, 5),
  })
  await host.mount('root')
  await host.tick(50)
  // The test host delivers to every observer of a function: only the one filtered to `session` may get it.
  const only = async (fn: string, session: string, payload: Json) => {
    for (const [sub, s] of host.subscriptions) {
      const { args, filters } = s as { args: Payload; filters: Payload }
      const wants = args?.session_id ?? filters?.['input.session_id']?.$eq
      if (s.fn === fn && wants === session) await host.deliver([[OBSERVED, sub, payload]])
    }
  }
  return {
    host,
    fake,
    acted: (detail, session = 'c2') => only('computer::act', session, { ok: true, detail }),
    changed: async (session = 'c2', print, [width, height] = [1280, 800]) => {
      const seq = (fake.seq[session] ?? 1) + 1
      fake.seq[session] = seq
      await only('computer::on-frame-changed', session, {
        session_id: session,
        frame_seq: seq,
        change: 'updated',
        width,
        height,
        fingerprint: print ?? `print-${seq}`,
      })
    },
  }
}

export const shown = (host: TestHost, tag: string): boolean => host.findAll(tag).some((n) => n.props?.visible !== false)

/** Every text drawn on the page on top, in one line. */
export function words(host: TestHost): string {
  const out: string[] = []
  const walk = (n: Payload | null) => {
    if (!n || n.props?.visible === false) return
    for (const k of ['title', 'subtitle', 'text', 'headline', 'detail', 'label', 'description']) {
      const v = n.props?.[k]
      if (typeof v === 'string' && v) out.push(v)
    }
    for (const list of Object.values(n.slots ?? {})) for (const c of list as Payload[]) walk(c)
  }
  walk(host.tree() as Payload | null)
  return out.join(' | ')
}
