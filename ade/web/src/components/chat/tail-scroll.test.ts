import { describe, expect, it } from 'vitest'
import {
  isAtTail,
  nextTailScrollTop,
  scrollTopAfterPrepend,
  type TailScrollState,
  tailCameToReader,
  tailDistanceFromBottom,
  tailScrollTarget,
  tailStateAfterScroll,
  wasTailGlideOverridden,
} from './tail-scroll'

describe('tail scroll state', () => {
  it('calculates the reachable bottom for short and long content', () => {
    expect(
      tailScrollTarget({ scrollTop: 0, scrollHeight: 80, clientHeight: 100 }),
    ).toBe(0)
    expect(
      tailScrollTarget({ scrollTop: 0, scrollHeight: 640, clientHeight: 240 }),
    ).toBe(400)
  })

  it('pauses on any meaningful upward movement, even next to the bottom', () => {
    const metrics = { scrollTop: 399, scrollHeight: 500, clientHeight: 100 }

    expect(tailStateAfterScroll('following', 400, metrics, true)).toBe('paused')
  })

  /* iOS WebKit reports scroll positions from its scrolling thread that can
     lag a programmatic write, and a collapsing card above the fold moves
     the offset too: both arrive as "scrolled up" with nobody touching the
     screen. Without a gesture behind it, an upward scroll event is never a
     reason to stop following. */
  it('ignores an upward scroll event that no gesture started', () => {
    const metrics = { scrollTop: 300, scrollHeight: 500, clientHeight: 100 }

    expect(tailStateAfterScroll('following', 400, metrics, false)).toBe(
      'following',
    )
    expect(tailStateAfterScroll('initializing', 400, metrics, false)).toBe(
      'initializing',
    )
  })

  it('keeps following when shrinking content clamps the viewport to its new tail', () => {
    const clampedToNewTail = {
      scrollTop: 380,
      scrollHeight: 480,
      clientHeight: 100,
    }

    expect(tailStateAfterScroll('following', 400, clampedToNewTail, true)).toBe(
      'following',
    )
    expect(
      tailStateAfterScroll('initializing', 400, clampedToNewTail, true),
    ).toBe('initializing')
    expect(tailStateAfterScroll('paused', 400, clampedToNewTail, true)).toBe(
      'paused',
    )
  })

  it('does not resume until the viewport reaches the actual tail', () => {
    const away = { scrollTop: 397, scrollHeight: 500, clientHeight: 100 }
    const atTail = { ...away, scrollTop: 398 }

    expect(isAtTail(away)).toBe(false)
    expect(tailStateAfterScroll('paused', 396, away, false)).toBe('paused')
    expect(isAtTail(atTail)).toBe(true)
    expect(tailStateAfterScroll('paused', 397, atTail, false)).toBe('following')
  })

  describe('a tail that comes to a paused reader', () => {
    /** Runs scroll events the way the list does; the offset first. */
    function read(...events: [top: number, target: number][]) {
      const [first, ...rest] = events
      let previous = { scrollTop: first[0], target: first[1] }
      let brought = false
      let state: TailScrollState = 'paused'
      for (const [scrollTop, target] of rest) {
        const metrics = {
          scrollTop,
          scrollHeight: target + 100,
          clientHeight: 100,
        }
        brought =
          state === 'paused' && tailCameToReader(brought, previous, metrics)
        state = tailStateAfterScroll(
          state,
          previous.scrollTop,
          metrics,
          false,
          brought,
        )
        previous = { scrollTop, target }
      }
      return state
    }

    it.each<[string, Parameters<typeof read>]>([
      [
        'a keyboard closes',
        [
          [380, 400],
          [100, 100],
        ],
      ],
      [
        'the message box folds after it, in steps the browser repeats',
        [
          [8541, 8583],
          [8535, 8535],
          [8491, 8491],
          [8491, 8491],
          [8490, 8491],
        ],
      ],
      [
        'it stops exactly where they read',
        [
          [360, 400],
          [360, 360],
          [360, 360],
        ],
      ],
    ])('does not take them along when %s', (_, events) => {
      expect(read(...events)).toBe('paused')
    })

    it.each<[string, Parameters<typeof read>]>([
      [
        'away and back',
        [
          [380, 400],
          [100, 100],
          [80, 100],
          [100, 100],
        ],
      ],
      [
        'down after the reply grew',
        [
          [380, 400],
          [100, 100],
          [200, 200],
        ],
      ],
    ])('follows again once they come back: %s', (_, events) => {
      expect(read(...events)).toBe('following')
    })

    it.each<[string, Parameters<typeof read>]>([
      [
        'a jump the list wrote itself',
        [
          [400, 400],
          [400, 400],
        ],
      ],
      [
        'a nudge of one pixel up and back',
        [
          [400, 400],
          [399, 400],
          [400, 400],
        ],
      ],
      [
        'the last half pixels of a smooth scroll',
        [
          [397.9, 400],
          [398.3, 400],
          [400, 400],
        ],
      ],
    ])('leaves every other way to the end as it was: %s', (_, events) => {
      expect(read(...events)).toBe('following')
    })
  })

  it('does not finish initialization from its own instant scroll event', () => {
    const atTail = { scrollTop: 400, scrollHeight: 500, clientHeight: 100 }

    expect(tailStateAfterScroll('initializing', 400, atTail, false)).toBe(
      'initializing',
    )
  })

  it('keeps following when content grows beyond the old proximity threshold', () => {
    const metrics = { scrollTop: 400, scrollHeight: 900, clientHeight: 100 }

    expect(tailDistanceFromBottom(metrics)).toBe(400)
    expect(tailStateAfterScroll('following', 400, metrics, false)).toBe(
      'following',
    )
  })
})

describe('tail scroll glide', () => {
  it('moves monotonically toward a mutable target without overshooting', () => {
    const first = nextTailScrollTop(0, 100, 16)
    const retargeted = nextTailScrollTop(first, 180, 16)

    expect(first).toBeGreaterThan(0)
    expect(first).toBeLessThan(100)
    expect(retargeted).toBeGreaterThan(first)
    expect(retargeted).toBeLessThan(180)
  })

  it('settles tiny remaining distances exactly at the tail', () => {
    expect(nextTailScrollTop(99.25, 100, 16)).toBe(100)
  })
})

describe('scrollTopAfterPrepend', () => {
  /* A page of 900px landed above: the row the reader was looking at is now
     900px further down, so the offset moves by exactly that. */
  it('moves the offset by the height that appeared above', () => {
    expect(
      scrollTopAfterPrepend({ scrollTop: 120, scrollHeight: 2000 }, 2900),
    ).toBe(1020)
  })

  it('does nothing when nothing was added', () => {
    expect(
      scrollTopAfterPrepend({ scrollTop: 340, scrollHeight: 2000 }, 2000),
    ).toBe(340)
  })

  /* The reader who just opened the session sits at the bottom of a short
     first page: offset 0, list shorter than the viewport. Shifting by the
     page that landed above puts the offset at (or past, where the browser
     clamps it) the new bottom, so they stay where they were and the top
     sentinel ends up a whole page away instead of still in view. Skipping
     the shift for a following reader is what let one open pull in every
     page of history. */
  it('keeps a reader at the bottom of a short list at the bottom', () => {
    expect(
      scrollTopAfterPrepend({ scrollTop: 0, scrollHeight: 800 }, 1700),
    ).toBe(900)
  })

  /* Content that shrank (a taller viewport, a collapsed card) cannot push
     the offset below the top. */
  it('clamps at the top', () => {
    expect(
      scrollTopAfterPrepend({ scrollTop: 10, scrollHeight: 2000 }, 1500),
    ).toBe(0)
  })
})

describe('tail glide override', () => {
  it('has nothing to compare before the first step', () => {
    expect(
      wasTailGlideOverridden(null, {
        scrollTop: 2406,
        scrollHeight: 3772,
        clientHeight: 600,
      }),
    ).toBe(false)
  })

  /* Safari at 115% zoom: the glide wrote 3073, the next frame read the
     position the person last scrolled to, with the layout unchanged. */
  it('catches the browser putting a step back', () => {
    expect(
      wasTailGlideOverridden(
        { scrollTop: 3073, scrollHeight: 3772, clientHeight: 600 },
        { scrollTop: 2406, scrollHeight: 3772, clientHeight: 600 },
      ),
    ).toBe(true)
  })

  it('ignores sub-pixel rounding at fractional zoom', () => {
    expect(
      wasTailGlideOverridden(
        { scrollTop: 2832.4, scrollHeight: 3772, clientHeight: 600 },
        { scrollTop: 2831.5, scrollHeight: 3772, clientHeight: 600 },
      ),
    ).toBe(false)
  })

  /* A shrinking list clamps the offset by itself; that is layout, not an
     override, and the glide keeps going. */
  it('does not count a layout change as an override', () => {
    expect(
      wasTailGlideOverridden(
        { scrollTop: 3400, scrollHeight: 3772, clientHeight: 600 },
        { scrollTop: 3100, scrollHeight: 3364, clientHeight: 600 },
      ),
    ).toBe(false)
  })

  it('ignores a reader scrolling forward during a glide', () => {
    expect(
      wasTailGlideOverridden(
        { scrollTop: 500, scrollHeight: 3772, clientHeight: 600 },
        { scrollTop: 540, scrollHeight: 3772, clientHeight: 600 },
      ),
    ).toBe(false)
  })

  it('ignores a clamp caused by a taller viewport', () => {
    expect(
      wasTailGlideOverridden(
        { scrollTop: 1550, scrollHeight: 2000, clientHeight: 400 },
        { scrollTop: 1400, scrollHeight: 2000, clientHeight: 600 },
      ),
    ).toBe(false)
  })
})
