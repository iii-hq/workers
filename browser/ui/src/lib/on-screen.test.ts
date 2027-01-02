import { describe, expect, it } from 'vitest'
import { watchInView } from './on-screen'

describe('watchInView', () => {
  it('follows a column that is swiped off the screen and back, until it ends', () => {
    let tell: (entries: { isIntersecting: boolean; intersectionRatio: number }[]) => void = () => {}
    let watched: Element | null = null
    let threshold = 0
    class Fake {
      constructor(callback: typeof tell, options: { threshold: number }) {
        tell = callback
        threshold = options.threshold
      }
      observe(el: Element) {
        watched = el
      }
      disconnect() {
        watched = null
      }
    }
    const at = (intersectionRatio: number) => ({ isIntersecting: true, intersectionRatio })
    const el = {} as Element
    const seen: boolean[] = []
    const end = watchInView(el, (inView) => seen.push(inView), Fake)
    expect(watched).toBe(el)
    // Without one the browser reports no step from some area to a bare edge.
    expect(threshold).toBeGreaterThan(0)
    tell([at(1)])
    tell([at(0.4), { isIntersecting: false, intersectionRatio: 0 }])
    tell([at(1)])
    // One swipe away: it still touches the edge of the screen.
    tell([at(0)])
    expect(seen).toEqual([true, false, true, false])
    end()
    expect(watched).toBeNull()
  })

  it('counts as in view where nothing can tell', () => {
    const seen: boolean[] = []
    watchInView({} as Element, (inView) => seen.push(inView), undefined)
    expect(seen).toEqual([true])
  })
})
