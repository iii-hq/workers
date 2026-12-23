// Run: node --test src/lib/touchGestures.test.ts (Node >= 23.6 strips types).
import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import {
  createTouchRecognizer,
  DOUBLE_TAP_MS,
  LONG_PRESS_MS,
  PINCH_SLOP_PX,
  SCROLL_PX_PER_NOTCH,
  SECOND_FINGER_MS,
  type TouchGesture,
  TWO_FINGER_TAP_MS,
} from './touchGestures.ts'

/** A fake clock: timers run only when the test advances time. */
function fakeClock() {
  let now = 0
  let nextId = 1
  const pending = new Map<number, { at: number; fn: () => void }>()
  return {
    timers: {
      set(fn: () => void, ms: number) {
        const id = nextId++
        pending.set(id, { at: now + ms, fn })
        return id
      },
      clear(handle: unknown) {
        pending.delete(handle as number)
      },
      now: () => now,
    },
    advance(ms: number) {
      const until = now + ms
      for (;;) {
        const due = [...pending.entries()].filter(([, t]) => t.at <= until).sort((a, b) => a[1].at - b[1].at)[0]
        if (!due) break
        pending.delete(due[0])
        now = due[1].at
        due[1].fn()
      }
      now = until
    },
  }
}

function setup() {
  const clock = fakeClock()
  const out: TouchGesture[] = []
  const r = createTouchRecognizer((g) => out.push(g), clock.timers)
  return { clock, out, r }
}

describe('touch recognizer', () => {
  it('a tap clicks the moment the finger lifts', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 100, y: 100 })
    clock.advance(80)
    assert.deepEqual(out, [])
    r.up(1, { x: 103, y: 101 })
    assert.deepEqual(out, [{ kind: 'click', at: { x: 100, y: 100 } }])
    clock.advance(DOUBLE_TAP_MS * 2)
    assert.equal(out.length, 1)
  })

  it('a quick second tap nearby clicks on the first spot, for the desktop to read a double click', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 100, y: 100 })
    r.up(1, { x: 100, y: 100 })
    clock.advance(120)
    r.down(2, { x: 108, y: 104 })
    r.up(2, { x: 108, y: 104 })
    clock.advance(120)
    r.down(3, { x: 95, y: 98 })
    r.up(3, { x: 95, y: 98 })
    assert.deepEqual(out, [
      { kind: 'click', at: { x: 100, y: 100 } },
      { kind: 'click', at: { x: 100, y: 100 }, repeat: true },
      { kind: 'click', at: { x: 100, y: 100 }, repeat: true },
    ])
  })

  it('taps far apart, or slow, each click where they land', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 10, y: 10 })
    r.up(1, { x: 10, y: 10 })
    clock.advance(100)
    r.down(2, { x: 200, y: 200 })
    r.up(2, { x: 200, y: 200 })
    clock.advance(DOUBLE_TAP_MS + 1)
    r.down(3, { x: 204, y: 203 })
    r.up(3, { x: 204, y: 203 })
    assert.deepEqual(out, [
      { kind: 'click', at: { x: 10, y: 10 } },
      { kind: 'click', at: { x: 200, y: 200 } },
      { kind: 'click', at: { x: 204, y: 203 } },
    ])
  })

  it('press and hold is a right click while the finger is still down', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 50, y: 60 })
    clock.advance(LONG_PRESS_MS)
    assert.deepEqual(out, [{ kind: 'right_click', at: { x: 50, y: 60 } }])
    r.move(1, { x: 90, y: 60 })
    r.up(1, { x: 90, y: 60 })
    clock.advance(DOUBLE_TAP_MS)
    assert.equal(out.length, 1)
  })

  it('one finger moved is a drag from where it went down to where it lifted', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 10, y: 10 })
    r.move(1, { x: 40, y: 10 })
    clock.advance(LONG_PRESS_MS * 2)
    r.move(1, { x: 120, y: 80 })
    r.up(1, { x: 120, y: 80 })
    assert.deepEqual(out, [{ kind: 'drag', from: { x: 10, y: 10 }, to: { x: 120, y: 80 } }])
  })

  it('a drag right after a tap clicks first', () => {
    const { out, r } = setup()
    r.down(1, { x: 10, y: 10 })
    r.up(1, { x: 10, y: 10 })
    r.down(2, { x: 12, y: 12 })
    r.move(2, { x: 80, y: 12 })
    r.up(2, { x: 80, y: 12 })
    assert.deepEqual(out, [
      { kind: 'click', at: { x: 10, y: 10 } },
      { kind: 'drag', from: { x: 12, y: 12 }, to: { x: 80, y: 12 } },
    ])
  })

  it('two fingers moving up scroll down, one notch per step of travel', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 100, y: 300 })
    r.down(2, { x: 200, y: 300 })
    const step = SCROLL_PX_PER_NOTCH
    // past the slop first, then three notches of travel
    for (let dy = 0; dy <= 3 * step + 12; dy += 4) {
      r.move(1, { x: 100, y: 300 - dy })
      r.move(2, { x: 200, y: 300 - dy })
    }
    r.up(1, { x: 100, y: 300 - 3 * step - 12 })
    r.up(2, { x: 200, y: 300 - 3 * step - 12 })
    clock.advance(LONG_PRESS_MS)
    const scrolls = out.filter((g) => g.kind === 'scroll')
    assert.equal(scrolls.length, out.length)
    const total = scrolls.reduce((sum, g) => sum + (g.kind === 'scroll' ? g.notches : 0), 0)
    assert.equal(total, 3)
    assert.deepEqual(scrolls[0], { kind: 'scroll', at: { x: 150, y: 300 }, notches: 1 })
  })

  it('two fingers moving down scroll up', () => {
    const { out, r } = setup()
    r.down(1, { x: 100, y: 100 })
    r.down(2, { x: 200, y: 100 })
    r.move(1, { x: 100, y: 100 + 2 * SCROLL_PX_PER_NOTCH + 12 })
    r.move(2, { x: 200, y: 100 + 2 * SCROLL_PX_PER_NOTCH + 12 })
    const total = out.reduce((sum, g) => sum + (g.kind === 'scroll' ? g.notches : 0), 0)
    assert.equal(total, -2)
  })

  it('a two-finger tap is a right click at the middle of the fingers', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 100, y: 100 })
    r.down(2, { x: 140, y: 120 })
    clock.advance(120)
    r.move(2, { x: 143, y: 121 })
    r.up(2, { x: 143, y: 121 })
    r.up(1, { x: 100, y: 100 })
    clock.advance(LONG_PRESS_MS * 2)
    assert.deepEqual(out, [{ kind: 'right_click', at: { x: 120, y: 110 } }])
  })

  it('a cancelled pointer emits nothing, and the next gesture starts clean', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 10, y: 10 })
    r.move(1, { x: 90, y: 10 })
    r.cancel(1)
    clock.advance(LONG_PRESS_MS * 2)
    assert.deepEqual(out, [])
    r.down(2, { x: 30, y: 30 })
    r.up(2, { x: 30, y: 30 })
    assert.deepEqual(out, [{ kind: 'click', at: { x: 30, y: 30 } }])
  })

  it('dispose drops a held press, and forgets the last tap', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 10, y: 10 })
    r.up(1, { x: 10, y: 10 })
    r.down(2, { x: 60, y: 60 })
    r.dispose()
    clock.advance(LONG_PRESS_MS * 2)
    r.down(3, { x: 12, y: 12 })
    r.up(3, { x: 12, y: 12 })
    assert.deepEqual(out, [
      { kind: 'click', at: { x: 10, y: 10 } },
      { kind: 'click', at: { x: 12, y: 12 } },
    ])
  })

  it('a pinch zooms, following the fingers, and its steps multiply to the whole spread change', () => {
    const { out, r } = setup()
    r.down(1, { x: 150, y: 200 })
    r.down(2, { x: 170, y: 200 })
    for (let d = 0; d <= 3 * PINCH_SLOP_PX; d += 5) {
      r.move(1, { x: 150 - d, y: 200 + d })
      r.move(2, { x: 170 + d, y: 200 + d })
    }
    const zooms = out.filter((g) => g.kind === 'zoom')
    assert.equal(zooms.length, out.length)
    assert.ok(zooms.length > 1)
    const total = zooms.reduce((product, g) => product * (g.kind === 'zoom' ? g.factor : 1), 1)
    const spread = 20 + 2 * 3 * PINCH_SLOP_PX
    assert.ok(Math.abs(total - spread / 20) < 1e-9)
    // The first step starts where the fingers rested; each next one where
    // the last left off, and the last ends where the fingers are.
    const first = zooms[0]
    const last = zooms[zooms.length - 1]
    assert.ok(first.kind === 'zoom' && last.kind === 'zoom')
    assert.deepEqual(first.from, { x: 160, y: 200 })
    assert.deepEqual(last.to, { x: 160, y: 200 + 3 * PINCH_SLOP_PX })
  })
})

describe('touch recognizer: what it must not do', () => {
  it('a pinch is neither a right click nor a scroll', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 150, y: 200 })
    r.down(2, { x: 170, y: 200 })
    for (let d = 0; d <= 3 * PINCH_SLOP_PX; d += 5) {
      r.move(1, { x: 150 - d, y: 200 })
      r.move(2, { x: 170 + d, y: 200 })
    }
    r.up(1, { x: 150 - 3 * PINCH_SLOP_PX, y: 200 })
    r.up(2, { x: 170 + 3 * PINCH_SLOP_PX, y: 200 })
    clock.advance(LONG_PRESS_MS * 2)
    assert.ok(out.length > 0 && out.every((g) => g.kind === 'zoom'))
  })

  it('a fast swipe, one finger reported ahead of the other, still scrolls', () => {
    const { out, r } = setup()
    r.down(1, { x: 100, y: 300 })
    r.down(2, { x: 200, y: 300 })
    for (let dy = 25; dy <= 100; dy += 25) {
      r.move(1, { x: 100, y: 300 - dy })
      r.move(2, { x: 200, y: 300 - dy })
    }
    const total = out.reduce((sum, g) => sum + (g.kind === 'scroll' ? g.notches : 0), 0)
    assert.equal(total, 2)
  })

  it('a pinch with one finger anchored does not scroll', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 100, y: 300 })
    r.down(2, { x: 120, y: 300 })
    for (let d = 0; d <= 240; d += 4) r.move(2, { x: 120, y: 300 - d })
    r.up(2, { x: 120, y: 60 })
    r.up(1, { x: 100, y: 300 })
    clock.advance(LONG_PRESS_MS * 2)
    assert.ok(out.length > 0 && out.every((g) => g.kind === 'zoom'))
  })

  it('two fingers resting past the tap window lift without a right click', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 100, y: 100 })
    r.down(2, { x: 140, y: 100 })
    clock.advance(TWO_FINGER_TAP_MS + 1)
    r.up(1, { x: 100, y: 100 })
    r.up(2, { x: 140, y: 100 })
    clock.advance(LONG_PRESS_MS * 2)
    assert.deepEqual(out, [])
  })

  it('a finger brushing in during a drag leaves the drag alone', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 10, y: 10 })
    clock.advance(SECOND_FINGER_MS + 50)
    r.move(1, { x: 60, y: 10 })
    r.down(2, { x: 200, y: 200 })
    r.up(2, { x: 200, y: 200 })
    r.move(1, { x: 90, y: 40 })
    r.up(1, { x: 90, y: 40 })
    assert.deepEqual(out, [{ kind: 'drag', from: { x: 10, y: 10 }, to: { x: 90, y: 40 } }])
  })

  it('two fingers landing together scroll even if the first slid a little', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 100, y: 300 })
    clock.advance(40)
    r.move(1, { x: 100, y: 285 })
    r.down(2, { x: 200, y: 285 })
    for (let dy = 0; dy <= 2 * SCROLL_PX_PER_NOTCH + 12; dy += 4) {
      r.move(1, { x: 100, y: 285 - dy })
      r.move(2, { x: 200, y: 285 - dy })
    }
    const total = out.reduce((sum, g) => sum + (g.kind === 'scroll' ? g.notches : 0), 0)
    assert.equal(out.length > 0 && out.every((g) => g.kind === 'scroll'), true)
    assert.equal(total, 2)
  })

  it('a third finger changes nothing', () => {
    const { out, r } = setup()
    r.down(1, { x: 100, y: 300 })
    r.down(2, { x: 200, y: 300 })
    r.down(3, { x: 150, y: 400 })
    for (let dy = 0; dy <= SCROLL_PX_PER_NOTCH + 12; dy += 4) {
      r.move(1, { x: 100, y: 300 - dy })
      r.move(2, { x: 200, y: 300 - dy })
      r.move(3, { x: 150, y: 400 + dy })
    }
    r.up(3, { x: 150, y: 400 })
    r.up(1, { x: 100, y: 248 })
    r.up(2, { x: 200, y: 248 })
    const total = out.reduce((sum, g) => sum + (g.kind === 'scroll' ? g.notches : 0), 0)
    assert.equal(total, 1)
  })

  it('a pointer that goes down again without lifting starts a clean gesture', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 100, y: 100 })
    r.move(1, { x: 300, y: 300 })
    // its lift never arrived
    r.down(1, { x: 500, y: 400 })
    r.up(1, { x: 500, y: 400 })
    clock.advance(LONG_PRESS_MS)
    assert.deepEqual(out, [{ kind: 'click', at: { x: 500, y: 400 } }])
  })

  it('moves and lifts of an unknown pointer are ignored', () => {
    const { clock, out, r } = setup()
    r.move(7, { x: 1, y: 1 })
    r.up(7, { x: 1, y: 1 })
    r.cancel(7)
    clock.advance(LONG_PRESS_MS * 2)
    assert.deepEqual(out, [])
  })
})
