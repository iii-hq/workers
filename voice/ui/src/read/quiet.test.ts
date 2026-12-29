import { expect, it, vi } from 'vitest'
import type { Reading } from './reading'
import { quietForDictation } from './quiet'

/** Something that tells its listeners, and a player the test speaks for. */
function rig() {
  const heard = new Set<() => void>()
  const played = new Set<() => void>()
  const controller = { listening: false, subscribe: (on: () => void) => { heard.add(on); return () => heard.delete(on) } }
  const now = { phase: 'speaking', asked: true }
  const pause = vi.fn()
  const off = quietForDictation(controller as never, {
    playback: { pause, getState: () => now, subscribe: (on: () => void) => { played.add(on); return () => played.delete(on) } },
    reader: { now: () => now },
  } as unknown as Reading)
  const tell = (all: Set<() => void>) => { for (const on of all) on() }
  return { pause, off, now, listeners: () => heard.size + played.size,
    dictates: (listening: boolean) => { controller.listening = listening; tell(heard) },
    plays: (phase: string, asked: boolean) => { Object.assign(now, { phase, asked }); tell(played) } }
}

it('pauses when a dictation begins, and not again with each word of it', () => {
  const { dictates, pause } = rig()
  dictates(true)
  expect(pause).toHaveBeenCalledOnce()
  // Asked for meanwhile, it goes on while the words come.
  dictates(true)
  dictates(true)
  expect(pause).toHaveBeenCalledOnce()
  dictates(false)
  dictates(true)
  expect(pause).toHaveBeenCalledTimes(2)
})

it('lets an answer wait that is only now read, and not what somebody asks for', () => {
  const { dictates, plays, pause, off, listeners } = rig()
  dictates(true)
  plays('loading', true)
  expect(pause).toHaveBeenCalledOnce()
  plays('loading', false)
  expect(pause).toHaveBeenCalledTimes(2)
  off()
  expect(listeners()).toBe(0)
})
