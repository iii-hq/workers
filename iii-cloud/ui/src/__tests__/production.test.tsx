// The person's yes to production is two calls: what the worker answers to the first goes back in the second, from this
// page, and until then the agent prepares only.
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { useLaunch } from '../asked'
import { base } from '../fixtures/base'
import { handOff, setReach } from '../handoff'
import { plainMessage } from '../model'
import { fakeHost } from './host'
import { flush, root, usePage } from './util'

usePage()

const REACH = 'iii-cloud::handoff::reach'
const AGAIN = { code: 'CONFIRM_AGAIN', message: 'That took too long, or this hand-off changed meanwhile.' }

/** The worker's side: a first call is answered with a word, and only that word gives it. */
const worker = (word = 'w-1') => {
  let reach = 'prepare'
  return (p: Record<string, unknown>) => {
    if (p.reach !== 'production' || p.confirm === word) reach = String(p.reach)
    else if (p.confirm) throw AGAIN
    else return { handoff_id: p.handoff_id, reach, told: false, confirm: word }
    return { handoff_id: p.handoff_id, reach, told: true }
  }
}
const of = (h: ReturnType<typeof fakeHost>, id: string) => h.calls.filter((c) => c.id === id).map((c) => c.payload)

let launch: ReturnType<typeof useLaunch> | undefined
const Launch = () => {
  launch = useLaunch()
  return null
}

describe('how far an agent may go', () => {
  it('sends the answer back for production, and says less in one call', async () => {
    const h = fakeHost(base, { [REACH]: worker() })
    expect((await setReach(h.host, 'h', 'production')).reach).toBe('production')
    expect(of(h, REACH)).toEqual([
      { handoff_id: 'h', reach: 'production' },
      { handoff_id: 'h', reach: 'production', confirm: 'w-1' },
    ])
    expect((await setReach(h.host, 'h', 'look')).reach).toBe('look')
    expect(of(h, REACH)).toHaveLength(3)
  })
})

describe('a hand-off that may act on production', () => {
  const start = async (
    made: Record<string, unknown>,
    more: Record<string, unknown> = {},
    chat: Record<string, unknown> = {},
  ) => {
    const h = fakeHost(base, {
      'iii-cloud::handoff': { id: 'h', marker: '[m]', reach: 'prepare', confirm: 'w-1', ...made },
      [REACH]: worker(),
      ...more,
    })
    Object.assign(h.host.chat as object, chat)
    await act(async () => root.render(<Launch />))
    return { h, go: () => handOff(h.host, base, 'ready', undefined, undefined, undefined, { reach: 'production' }) }
  }

  it('is given it at once in the chat the worker started', async () => {
    const { h, go } = await start({ delivered: true, session_id: 's1' })
    await go()
    expect(of(h, 'iii-cloud::handoff')[0]).toMatchObject({ kind: 'ready', reach: 'production' })
    expect(of(h, REACH)).toEqual([{ handoff_id: 'h', reach: 'production', confirm: 'w-1' }])
    await flush()
    expect(launch?.kind).toBe('sent')
  })

  it('is given it after its chat has a name, with what naming it answered', async () => {
    const chat = { openDraft: vi.fn(() => 'd1'), requestWorkingDirectoryChange: vi.fn(async () => true) }
    for (const [bound, word] of [
      [{ session_id: 'd1' }, 'w-1'],
      [{ session_id: 'd1', confirm: 'w-2' }, 'w-2'],
    ] as const) {
      const { h, go } = await start(
        { delivered: false },
        { 'iii-cloud::handoff::bind': bound, [REACH]: worker(word) },
        chat,
      )
      await go()
      await flush()
      const order = h.calls.map((c) => c.id).filter((id) => id.startsWith('iii-cloud::handoff'))
      expect(order).toEqual(['iii-cloud::handoff', 'iii-cloud::handoff::bind', REACH])
      expect(of(h, REACH)[0]).toMatchObject({ confirm: word })
    }
  })

  it('says it in words when the worker does not take it, and sends nothing twice', async () => {
    const { h, go } = await start(
      { delivered: true, session_id: 's1' },
      {
        [REACH]: () => {
          throw AGAIN
        },
      },
    )
    await go()
    await flush()
    expect(launch).toMatchObject({ kind: 'refused', error: { code: 'CONFIRM_AGAIN' } })
    expect(plainMessage(AGAIN)).toBe(AGAIN.message)
    expect(of(h, REACH)).toHaveLength(1)
  })

  it('asks for nothing more when nobody asked for production', async () => {
    const { h } = await start({})
    const plain = fakeHost(base, {
      'iii-cloud::handoff': { id: 'h', marker: '[m]', delivered: true, session_id: 's1' },
    })
    await handOff(plain.host, base, 'ready')
    expect(of(plain, 'iii-cloud::handoff')[0]).not.toHaveProperty('reach')
    expect(of(plain, REACH)).toEqual([])
    expect(of(h, REACH)).toEqual([])
  })
})
