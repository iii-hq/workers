/** Acme's three computers on Friday 18 December 2026, as the boards have them. */
export const NOW = Date.UTC(2026, 11, 18, 17, 26, 8)
export const SAO_PAULO = 'America/Sao_Paulo'
/** A time of that afternoon in São Paulo. */
export const at = (h: number, m: number, s = 0): number => Date.UTC(2026, 11, 18, h + 3, m, s)

type Json = Record<string, unknown>

const machine = (session: string, more: Json): Json => ({
  session_id: session,
  computer: `${session}-1`,
  os: 'linux',
  screen: { width: 1280, height: 800 },
  created_ms: at(14, 6),
  last_used_ms: at(14, 6),
  screencast_active: false,
  coordinates: { supported: true },
  semantic: { supported: false, reason: 'only the computer the worker runs on' },
  resizable: false,
  ...more,
})

export const SANDBOX = machine('c2', { endpoint: 'sandbox:5b1f', resizable: true })
export const MAC = machine('c1', {
  endpoint: 'native',
  os: 'macos',
  screen: { width: 1512, height: 945 },
  created_ms: at(14, 0),
  semantic: { supported: true },
})
export const DESK = machine('c3', { endpoint: 'ws://packing-desk.acme.internal:8000', created_ms: at(9, 0) })

export const COUNT_SHELF = { id: 'chat-7', name: 'Count shelf C' }

let ids = 0
/** An act on `of`, with its two pictures. */
export function act(of: Json, when: number, more: Json): Json {
  const id = String(++ids).padStart(6, '0')
  const screen = of.screen as { width: number; height: number }
  const picture = (side: string) => ({
    id: `${of.computer}-${id}${side}`,
    width: screen.width,
    height: screen.height,
    timestamp: when,
  })
  return {
    id,
    session_id: of.session_id,
    computer: of.computer,
    timestamp: when,
    function: 'computer::act',
    ok: true,
    settled: true,
    changed: true,
    conversation: of === MAC ? undefined : COUNT_SHELF,
    before: picture('b'),
    after: picture('a'),
    ...more,
  }
}

const task = { run: 'run-1', app: 'Tally', function: 'computer::run' }
const CONFIRM = { action: 'click', x: 127, y: 410, changed: false }

/** Newest first, as the worker lists them. */
export const ACTS: Json[] = [
  act(DESK, at(14, 18), { action: 'press', keys: ['enter'] }),
  act(SANDBOX, at(14, 21, 20), { action: 'click', x: 200, y: 60 }),
  act(SANDBOX, at(14, 22, 5), { action: 'scroll', x: 640, y: 400, scroll_x: 0, scroll_y: 3 }),
  act(SANDBOX, at(14, 23, 2), { action: 'click', x: 1100, y: 120 }),
  act(SANDBOX, at(14, 23, 20), { action: 'type', characters: 20 }),
  act(SANDBOX, at(14, 23, 40), { action: 'click', x: 980, y: 420 }),
  act(SANDBOX, at(14, 24, 30), { action: 'click', x: 1100, y: 700 }),
  act(MAC, at(14, 25, 10), { action: 'invoke', target: { role: 'button', name: 'Add a line' }, ...task }),
  act(MAC, at(14, 25, 14), {
    action: 'set_value',
    characters: 4,
    target: { role: 'text_field', name: 'Delivery' },
    ...task,
  }),
  act(MAC, at(14, 25, 22), {
    action: 'set_value',
    characters: 2,
    target: { role: 'text_field', name: 'Count' },
    ...task,
  }),
  act(SANDBOX, at(14, 25, 30), CONFIRM),
  act(SANDBOX, at(14, 25, 45), CONFIRM),
  act(SANDBOX, at(14, 26, 0), CONFIRM),
].reverse()

export const ASKING = {
  run: 'run-1',
  app: 'Tally',
  stage: 'asking',
  started_ms: at(14, 25, 5),
  ended_ms: at(14, 25, 40),
}
export const TASK: Json = {
  ...ASKING,
  status: 'needs_text',
  app_name: 'Tally',
  goal: 'delivery 4418 is on the stock sheet',
  asks: 'Shelf',
  input_keys: ['Delivery', 'Count'],
  answerable: true,
}
