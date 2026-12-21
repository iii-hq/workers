// Run: node --test src/lib/touchGestures.test.ts (Node >= 23.6 strips types).
import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import {
  createTouchRecognizer,
  DOUBLE_TAP_MS,
  diffTyped,
  LONG_PRESS_MS,
  SCROLL_PX_PER_NOTCH,
  type TouchGesture,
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
  it('a tap is a click once the double-tap window passes', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 100, y: 100 })
    clock.advance(80)
    r.up(1, { x: 103, y: 101 })
    assert.deepEqual(out, [])
    clock.advance(DOUBLE_TAP_MS)
    assert.deepEqual(out, [{ kind: 'click', at: { x: 100, y: 100 } }])
  })

  it('two quick taps on the same spot are one double click', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 100, y: 100 })
    r.up(1, { x: 100, y: 100 })
    clock.advance(120)
    r.down(2, { x: 108, y: 104 })
    r.up(2, { x: 108, y: 104 })
    clock.advance(DOUBLE_TAP_MS * 2)
    assert.deepEqual(out, [{ kind: 'double_click', at: { x: 100, y: 100 } }])
  })

  it('two quick taps far apart are two clicks, in order', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 10, y: 10 })
    r.up(1, { x: 10, y: 10 })
    clock.advance(100)
    r.down(2, { x: 200, y: 200 })
    assert.deepEqual(out, [{ kind: 'click', at: { x: 10, y: 10 } }])
    r.up(2, { x: 200, y: 200 })
    clock.advance(DOUBLE_TAP_MS)
    assert.deepEqual(out, [
      { kind: 'click', at: { x: 10, y: 10 } },
      { kind: 'click', at: { x: 200, y: 200 } },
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
    clock.advance(LONG_PRESS_MS * 2)
    r.up(2, { x: 140, y: 120 })
    r.up(1, { x: 100, y: 100 })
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
    clock.advance(DOUBLE_TAP_MS)
    assert.deepEqual(out, [{ kind: 'click', at: { x: 30, y: 30 } }])
  })

  it('dispose drops a waiting tap', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 10, y: 10 })
    r.up(1, { x: 10, y: 10 })
    r.dispose()
    clock.advance(DOUBLE_TAP_MS * 2)
    assert.deepEqual(out, [])
  })
})

describe('diffTyped', () => {
  it('reads appended text', () => {
    assert.deepEqual(diffTyped('\n\n', '\n\nhi'), { erased: 0, typed: 'hi' })
  })
  it('reads a backspace', () => {
    assert.deepEqual(diffTyped('\n\n', '\n'), { erased: 1, typed: '' })
  })
  it('reads an autocorrect swap as erase and retype', () => {
    assert.deepEqual(diffTyped('\n\nhelo', '\n\nhello '), { erased: 1, typed: 'lo ' })
  })
})
