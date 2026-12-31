import { describe, expect, it, vi } from 'vitest'
import type { DraftPlace } from './held-place'
import { type Destination, KeptPlaces } from './kept-places'

/** A controller with the dictations it keeps, the newest last. */
function kept() {
  let all: object[] = []
  const places = new KeptPlaces({ newestKept: () => all.at(-1) ?? null, isKept: (one) => all.includes(one) })
  return {
    places,
    fails: (one: object) => { all = [...all.filter((it) => it !== one), one] },
    settles: (one: object) => { all = all.filter((it) => it !== one) },
  }
}
const inChat = (sessionId: string) => {
  const release = vi.fn()
  const place: DraftPlace = { sessionId, around: () => ({ before: '', after: '' }), insert: () => true, release }
  return { to: { target: null, place } satisfies Destination, release }
}

describe('KeptPlaces', () => {
  it('gives each kept dictation its own place back, whatever ran since', () => {
    const { places, fails, settles } = kept()
    const [one, two] = [{}, {}]
    const [a, b] = [inChat('a'), inChat('b')]
    fails(one)
    places.ended(() => a.to)
    // The one after it was written: only what is kept has a place here.
    const written = vi.fn(() => b.to)
    places.ended(written)
    expect(written).not.toHaveBeenCalled()
    fails(two)
    places.ended(() => b.to)
    places.tidy()
    expect(places.take()).toBe(b.to)
    settles(two)
    expect(places.take()).toBe(a.to)
    expect(a.release).not.toHaveBeenCalled()
  })

  it('keeps the text box a dictation was said into', () => {
    const { places, fails } = kept()
    const target = {} as HTMLElement
    fails({})
    places.ended(() => ({ target, place: null }))
    expect(places.take()?.target).toBe(target)
  })

  it('takes the place back when it fails again', () => {
    const { places, fails } = kept()
    const [one, a] = [{}, inChat('a')]
    fails(one)
    places.ended(() => a.to)
    const again = places.take()
    expect(places.take()).toBeNull()
    fails(one)
    places.ended(() => again as Destination)
    expect(places.take()).toBe(a.to)
  })

  it('gives a place up once the person threw the dictation away, and only that one', () => {
    const { places, fails, settles } = kept()
    const [one, two] = [{}, {}]
    const [a, b] = [inChat('a'), inChat('b')]
    fails(one)
    places.ended(() => a.to)
    fails(two)
    places.ended(() => b.to)
    settles(two)
    places.tidy()
    expect(b.release).toHaveBeenCalledOnce()
    expect(a.release).not.toHaveBeenCalled()
    expect(places.take()).toBe(a.to)
    places.dispose()
    expect(a.release).not.toHaveBeenCalled()
  })
})
