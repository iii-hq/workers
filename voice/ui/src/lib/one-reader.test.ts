import { afterEach, describe, expect, it, vi } from 'vitest'
import { onPassedOn, takeTurn } from './one-reader'

afterEach(() => vi.unstubAllGlobals())
const settle = () => new Promise((resolve) => setTimeout(resolve, 5))

/** The part of the browser's locks that is used. */
function locks() {
  const holders = new Map<string, () => void>()
  return { request: (name: string, options: { steal?: boolean }, run: (lock: object | null) => Promise<void> | undefined) =>
    new Promise<void>((resolve, reject) => {
      const other = holders.get(name)
      if (other && !options.steal) { void Promise.resolve(run(null)).then(resolve); return }
      const lost = () => reject(new DOMException('stolen', 'AbortError'))
      holders.set(name, lost)
      other?.()
      void Promise.resolve(run({})).then(() => {
        if (holders.get(name) === lost) holders.delete(name)
        resolve()
      })
    }) }
}

describe.each([['with the locks of the browser', true], ['on a page without them', false]])('who reads a chat, %s', (_, has) => {
  it('is one place, until it gives it back or another one is asked by hand', async () => {
    vi.stubGlobal('navigator', has ? { locks: locks() } : {})
    const place = () => ({ turn: vi.fn(), lost: vi.fn() })
    const [first, second, third, elsewhere] = [place(), place(), place(), place()]
    const end = takeTurn('chat', false, first.turn, first.lost)
    takeTurn('chat', false, second.turn, second.lost)
    takeTurn('another chat', false, elsewhere.turn, elsewhere.lost)
    await settle()
    expect(first.turn).toHaveBeenCalledOnce()
    expect(second.turn).not.toHaveBeenCalled()
    expect(elsewhere.turn).toHaveBeenCalledOnce()

    const endThird = takeTurn('chat', true, third.turn, third.lost)
    await settle()
    expect(third.turn).toHaveBeenCalledOnce()
    expect(first.lost).toHaveBeenCalledOnce()
    // Whoever lost it gives nothing back that is another's.
    end()
    takeTurn('chat', false, second.turn, second.lost)
    await settle()
    expect(second.turn).not.toHaveBeenCalled()

    endThird()
    await settle()
    expect(third.lost).not.toHaveBeenCalled()
    takeTurn('chat', false, second.turn, second.lost)
    await settle()
    expect(second.turn).toHaveBeenCalledOnce()
  })
  it('goes on to another place of the page when one goes, and not when it falls silent', async () => {
    vi.stubGlobal('navigator', has ? { locks: locks() } : {})
    for (const pass of [true, false]) {
      const second = vi.fn()
      const end = takeTurn(`passed ${pass}`, false, vi.fn(), vi.fn())
      const off = onPassedOn(`passed ${pass}`, () => { takeTurn(`passed ${pass}`, false, second, vi.fn()) })
      await settle()
      end(pass)
      await settle()
      expect(second).toHaveBeenCalledTimes(pass ? 1 : 0)
      off()
    }
  })
})
