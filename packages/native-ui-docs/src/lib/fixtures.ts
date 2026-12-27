/**
 * The fake `docs::` functions behind the live examples: what `iii.call` and
 * `iii.on` reach in the browser preview instead of an engine. Deterministic
 * where a screenshot may see them, small, and with no network but the site's
 * own public/shots.
 */

import { type CallHandler, HostError, type Json, type ObserverHandler } from '@iii-dev/native-ui-web/host'
import { BASE_PATH } from './site'

const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))

const field = (payload: Json, key: string): Json | undefined =>
  payload && typeof payload === 'object' && !Array.isArray(payload) ? payload[key] : undefined

// ── Tickets (the board example) ─────────────────────────────────────────────

const TICKETS: { id: string; title: string; lane: number; hue: string; points: number }[] = [
  { id: 'DOC-1', title: 'Props table from catalog.json', lane: 2, hue: 'blue', points: 3 },
  { id: 'DOC-2', title: 'Live previews in a Web Worker', lane: 1, hue: 'purple', points: 5 },
  { id: 'DOC-3', title: 'Icons page with search', lane: 2, hue: 'teal', points: 2 },
  { id: 'DOC-4', title: 'llms.txt and a .md per page', lane: 1, hue: 'green', points: 3 },
  { id: 'DOC-5', title: 'Chart readout on hover', lane: 0, hue: 'amber', points: 2 },
  { id: 'DOC-6', title: 'Dark and light previews', lane: 0, hue: 'rose', points: 1 },
  { id: 'DOC-7', title: 'Compact and wide toggle', lane: 0, hue: 'blue', points: 2 },
  { id: 'DOC-8', title: 'Screenshots for the review', lane: 0, hue: 'purple', points: 1 },
]

// ── Chat (older messages) ───────────────────────────────────────────────────

const LINES = [
  'Did the preview build pass?',
  'Yes, every example compiles with **buildNativeUi**.',
  'Nice. Does the chart scrub on a phone?',
  'It does: drag along it and the readout follows; let go to select.',
  'And the code blocks?',
  'Highlighted with the app theme, see `CodeView`.',
]
const OLDEST = 1
const AUTHORS = ['Ada Lovelace', 'Claude']

function olderMessages(before: number, count: number): Json {
  const from = Math.max(OLDEST, before - count)
  const out: Json[] = []
  // Spread the history over the last day, two minutes apart.
  const now = Date.now()
  for (let id = from; id < before; id++) {
    out.push({ id, who: AUTHORS[id % 2], text: LINES[id % LINES.length], at: now - (200 - id) * 120_000 })
  }
  return { messages: out, more: from > OLDEST }
}

// ── Files (the pictures and pages of Canvas, Compare and HtmlView) ──────────

/** `length` bytes of public/shots/<path> from `offset`, in base64, as a worker answers for a file it has. */
async function shot(path: string, offset: number, length: number): Promise<Json> {
  const found = /^[a-z0-9-]+\.(webp|html)$/.test(path) ? await fetch(`${BASE_PATH}/shots/${path}`) : null
  if (!found?.ok) throw new HostError('not_found', `There is no ${path}`)
  const bytes = new Uint8Array(await found.arrayBuffer())
  let part = ''
  for (const byte of bytes.subarray(offset, offset + length)) part += String.fromCharCode(byte)
  return { data: btoa(part), size: bytes.length, mime: path.endsWith('.html') ? 'text/html' : 'image/webp' }
}

// ── Calls ───────────────────────────────────────────────────────────────────

export const calls: Record<string, CallHandler> = {
  /** Answers with what it got. */
  'docs::echo': (payload) => ({ echo: payload ?? null, at: Date.now() }),
  /** Takes a while (1.2 s by default, `{ ms }` otherwise). */
  'docs::slow': async (payload) => {
    const ms = Number(field(payload, 'ms') ?? 1200)
    await wait(Math.min(Math.max(ms, 0), 10_000))
    return { ok: true, ms }
  },
  /** Always fails, the way an engine function that threw does. */
  'docs::fail': () => {
    throw new HostError('invocation_failed', 'docs::fail always fails (a fake function of the docs site)')
  },
  /** A short reply to a chat message, after a moment. */
  'docs::chat::reply': async (payload) => {
    await wait(700)
    const text = String(field(payload, 'text') ?? '')
    return { who: 'Claude', text: text ? `You said: *${text}*` : 'Say something!', at: Date.now() }
  },
  /** The board's tickets. */
  'docs::tickets::list': async () => {
    await wait(300)
    return { tickets: TICKETS.map((t) => ({ ...t })) }
  },
  /** Moves a ticket (accepts every move). */
  'docs::tickets::move': async (payload) => {
    await wait(250)
    return { ok: true, id: field(payload, 'id') ?? null, lane: field(payload, 'lane') ?? null }
  },
  /** Up to 20 messages older than `before`; `more` is false at the start of the history. */
  'docs::messages::older': async (payload) => {
    await wait(400)
    const before = Number(field(payload, 'before') ?? 200)
    return olderMessages(before, 20)
  },
  /** A picture or a page, a part at a time. Every width `w` of a picture is the same one here. */
  'docs::shots::file': (payload) =>
    shot(String(field(payload, 'path')), Number(field(payload, 'offset') ?? 0), Number(field(payload, 'length') ?? 0)),
}

// ── Observed functions ──────────────────────────────────────────────────────

/** A smooth, deterministic wobble around `base`. */
const wobble = (base: number, amp: number, t: number) => Math.round(base + amp * Math.sin(t / 2.3) * Math.cos(t / 5.1))

export const observers: Record<string, ObserverHandler> = {
  /** A metrics sample every 1.5 s, like a worker that publishes its numbers. */
  'docs::metrics': (emit) => {
    let t = 0
    const tick = () => {
      t++
      emit({
        at: Date.now(),
        latency: wobble(180, 60, t) + (t % 9 === 0 ? 90 : 0),
        rps: wobble(1200, 300, t + 3),
        errors: Math.max(0, wobble(4, 4, t + 7)),
        cpu: Math.min(0.99, Math.max(0.05, 0.55 + 0.35 * Math.sin(t / 4))),
      })
    }
    const timer = setInterval(tick, 1500)
    return () => clearInterval(timer)
  },
  /** A message every 4 s (the API example's `iii.on`). */
  'docs::on-message': (emit) => {
    let n = 0
    const timer = setInterval(() => {
      n++
      emit({ n, text: `Event ${n} from docs::on-message`, at: Date.now() })
    }, 4000)
    return () => clearInterval(timer)
  },
}
