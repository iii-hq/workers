/**
 * Whose call it is, with the real SDK over a socket of the test: an event that
 * an agent caused lends the agent's session to what the page calls, and the
 * control plane then answered the Activity with that agent's project alone.
 */

import { registerWorker } from 'iii-browser-sdk'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { type IiiClient, wrapSdk } from './iii-client'

type Wire = Record<string, unknown> & { type: string }

const AGENT = 'iii.session.id=s-fix'
const HANDLER = 'iii::test::work'
const LIST = 'control-plane::activities::list'

let sent: Wire[] = []
let socket: FakeSocket

class FakeSocket {
  static readonly OPEN = 1
  readyState = 1
  onopen: (() => void) | null = null
  onmessage: ((event: { data: string }) => void) | null = null
  onclose: (() => void) | null = null
  onerror: (() => void) | null = null
  constructor() {
    socket = this
    setTimeout(() => this.onopen?.(), 0)
  }
  send(data: string) {
    sent.push(JSON.parse(data) as Wire)
  }
  close() {}
}

const calls = (id: string) =>
  sent.filter((m) => m.type === 'invokefunction' && m.function_id === id)
const tick = () => new Promise((r) => setTimeout(r, 5))

/** What the engine sends: a call of the page's function, an observer's or somebody's. */
function invoke(how: { activation: boolean }) {
  socket.onmessage?.({
    data: JSON.stringify({
      type: 'invokefunction',
      invocation_id: crypto.randomUUID(),
      function_id: `${HANDLER}::tab`,
      data: null,
      baggage: AGENT,
      observe_depth: 1,
      ...(how.activation ? { activation: { observer_id: 'o-1' } } : {}),
    }),
  })
}

describe('whose call it is', () => {
  let client: IiiClient

  beforeEach(async () => {
    sent = []
    vi.stubGlobal('WebSocket', FakeSocket)
    client = wrapSdk(registerWorker('ws://engine.test'), 'tab')
    await tick()
  })

  afterEach(async () => {
    await client.dispose()
    vi.unstubAllGlobals()
  })

  it('reads for the person what an event of an agent asked to read again', async () => {
    client.on(HANDLER, () => void client.call(LIST).catch(() => {}))
    invoke({ activation: true })
    await tick()
    expect(calls(LIST)).toHaveLength(1)
    expect(calls(LIST)[0].baggage ?? '').toBe('')
  })

  it('presses for the person while the handler of such an event still runs', async () => {
    client.on(HANDLER, () => new Promise<void>(() => {}))
    invoke({ activation: true })
    await tick()
    void client.call('iii-cloud::deploy').catch(() => {})
    await tick()
    expect(calls('iii-cloud::deploy')[0].baggage ?? '').toBe('')
  })

  it('keeps who called a function of this page', async () => {
    client.on(HANDLER, () => void client.call(LIST).catch(() => {}))
    invoke({ activation: false })
    await tick()
    expect(calls(LIST)[0].baggage).toBe(AGENT)
  })
})
