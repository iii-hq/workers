import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Player, type Sound } from '../src/player'

const blob = () => Promise.resolve(new Blob(['x']))
const setup = () => {
  const sound = {
    src: '',
    currentTime: 0,
    duration: 8,
    onended: null as (() => void) | null,
    plays: false,
    refuse: false,
  }
  const audio = Object.assign(sound, {
    play: async () => {
      if (sound.refuse) throw new DOMException('x', 'NotAllowedError')
      sound.plays = true
    },
    pause: () => void (sound.plays = false),
  })
  return { audio, player: new Player(() => audio as unknown as Sound) }
}
const settle = () => vi.advanceTimersByTimeAsync(0)
beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('URL', { createObjectURL: () => `blob:${Math.random()}`, revokeObjectURL: () => {} })
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('voice messages', () => {
  it('play, rest and go on where they were', async () => {
    const { audio, player } = setup()
    player.toggle('a', blob)
    expect(player.of('a')?.state).toBe('loads')
    await settle()
    audio.currentTime = 3
    await vi.advanceTimersByTimeAsync(60)
    expect(player.of('a')).toEqual({ state: 'plays', at: 3, error: null })
    player.toggle('a', blob)
    expect([player.of('a')?.state, audio.plays]).toEqual(['rests', false])
    player.toggle('a', blob)
    await settle()
    expect([player.of('a')?.state, audio.currentTime]).toEqual(['plays', 3])
  })

  it('play one at a time', async () => {
    const { audio, player } = setup()
    player.toggle('a', blob)
    await settle()
    const first = audio.src
    player.toggle('b', blob)
    await settle()
    expect([player.of('a'), player.of('b')?.state, audio.src === first]).toEqual([null, 'plays', false])
  })

  it('plays only the last one pressed while both are on their way', async () => {
    const { player, audio } = setup()
    let slow: (value: Blob) => void = () => {}
    player.toggle('a', () => new Promise((ok) => (slow = ok)))
    player.toggle('b', blob)
    await settle()
    const link = audio.src
    slow(new Blob(['a']))
    await settle()
    expect([player.of('a'), player.of('b')?.state, audio.src]).toEqual([null, 'plays', link])
  })

  it('begin where the wave was pressed', async () => {
    const { audio, player } = setup()
    player.seek('a', 5, blob)
    await settle()
    expect([player.of('a')?.state, audio.currentTime]).toEqual(['plays', 5])
    player.seek('a', 1, blob)
    expect([player.of('a')?.at, audio.currentTime]).toEqual([1, 1])
  })

  it('are at their beginning once they ended', async () => {
    const { audio, player } = setup()
    player.toggle('a', blob)
    await settle()
    audio.onended?.()
    expect(player.of('a')).toEqual({ state: 'rests', at: 0, error: null })
  })

  it('say what is wrong, and that another press is needed', async () => {
    const { audio, player } = setup()
    player.toggle('a', () => Promise.reject(new Error('OFFLINE: caio is away')))
    await settle()
    expect(player.of('a')).toMatchObject({ state: 'rests', error: 'Caio is away' })
    audio.refuse = true
    player.toggle('a', blob)
    await settle()
    expect(player.of('a')?.error).toMatch(/Press again/)
    audio.refuse = false
    player.toggle('a', blob)
    await settle()
    expect(player.of('a')).toMatchObject({ state: 'plays', error: null })
  })

  it('stop with the message', async () => {
    const { audio, player } = setup()
    const [inConversation, inThread, other] = [player.drawn('a'), player.drawn('a'), player.drawn('b')]
    player.toggle('a', blob)
    await settle()
    other()
    // The thread is closed, and the message still stands in the conversation.
    inThread()
    expect([player.of('a')?.state, audio.plays]).toEqual(['plays', true])
    inConversation()
    expect([player.of('a'), audio.plays]).toEqual([null, false])
  })
})
