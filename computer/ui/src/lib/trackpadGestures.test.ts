// Run: node --test src/lib/trackpadGestures.test.ts (Node >= 23.6 strips types).
import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { createTrackpadRecognizer, pointerTravel, TRACKPAD_HOLD_MS, type TrackpadGesture } from './trackpadGestures.ts'
import { DOUBLE_TAP_MS, PINCH_SLOP_PX, SCROLL_PX_PER_NOTCH, TWO_FINGER_TAP_MS } from './touchGestures.ts'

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
  const out: TrackpadGesture[] = []
  const r = createTrackpadRecognizer((g) => out.push(g), clock.timers)
  return { clock, out, r }
}
const moves = (out: TrackpadGesture[]) => out.filter((g) => g.kind === 'move')
const travel = (out: TrackpadGesture[]) =>
  moves(out).reduce((t, g) => (g.kind === 'move' ? { x: t.x + g.dx, y: t.y + g.dy } : t), { x: 0, y: 0 })

describe('trackpad recognizer', () => {
  it('a tap clicks at once, wherever the finger is', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 300, y: 600 })
    clock.advance(60)
    r.up(1, { x: 302, y: 601 })
    assert.deepEqual(out, [{ kind: 'click' }])
  })

  it('a quick second tap repeats the click, a late one does not', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 10, y: 10 })
    r.up(1, { x: 10, y: 10 })
    clock.advance(DOUBLE_TAP_MS - 50)
    r.down(2, { x: 200, y: 200 })
    r.up(2, { x: 200, y: 200 })
    clock.advance(DOUBLE_TAP_MS + 50)
    r.down(3, { x: 10, y: 10 })
    r.up(3, { x: 10, y: 10 })
    assert.deepEqual(out, [{ kind: 'click' }, { kind: 'click', repeat: true }, { kind: 'click' }])
  })

  it('a slide moves the pointer by all of its travel and never clicks', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 100, y: 100 })
    clock.advance(16)
    r.move(1, { x: 105, y: 100 })
    assert.equal(out.length, 0, 'within the slop nothing moves yet')
    clock.advance(16)
    r.move(1, { x: 130, y: 110 })
    clock.advance(16)
    r.move(1, { x: 160, y: 130 })
    r.up(1, { x: 170, y: 140 })
    assert.ok(out.every((g) => g.kind === 'move' && !g.dragging))
    assert.deepEqual(travel(out), { x: 70, y: 40 })
  })

  it('a slide right after a tap is no double click', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 10, y: 10 })
    r.up(1, { x: 10, y: 10 })
    r.down(2, { x: 10, y: 10 })
    r.move(2, { x: 80, y: 10 })
    r.up(2, { x: 80, y: 10 })
    clock.advance(50)
    r.down(3, { x: 80, y: 10 })
    r.up(3, { x: 80, y: 10 })
    assert.deepEqual(
      out.filter((g) => g.kind === 'click'),
      [{ kind: 'click' }, { kind: 'click' }],
    )
  })

  it('hold, then slide: a drag with the button down, released at the lift', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 100, y: 100 })
    clock.advance(TRACKPAD_HOLD_MS)
    assert.deepEqual(out, [{ kind: 'hold' }])
    r.move(1, { x: 140, y: 100 })
    r.move(1, { x: 180, y: 120 })
    r.up(1, { x: 180, y: 120 })
    assert.ok(moves(out).every((g) => g.kind === 'move' && g.dragging))
    assert.deepEqual(travel(out), { x: 80, y: 20 })
    assert.deepEqual(out.at(-1), { kind: 'release', dragged: true })
    assert.equal(out.filter((g) => g.kind === 'click').length, 0)
  })

  it('a hold that never slides is a slow tap: it clicks', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 100, y: 100 })
    clock.advance(TRACKPAD_HOLD_MS + 200)
    r.up(1, { x: 102, y: 101 })
    assert.deepEqual(out, [{ kind: 'hold' }, { kind: 'release', dragged: false }, { kind: 'click' }])
  })

  it('a quick two-finger tap right-clicks', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 100, y: 100 })
    r.down(2, { x: 160, y: 100 })
    clock.advance(TWO_FINGER_TAP_MS - 100)
    r.up(1, { x: 100, y: 100 })
    r.up(2, { x: 160, y: 100 })
    assert.deepEqual(out, [{ kind: 'right_click' }])
  })

  it('two fingers moving up together scroll down, and move no pointer', () => {
    const { out, r } = setup()
    r.down(1, { x: 100, y: 400 })
    r.down(2, { x: 160, y: 400 })
    for (let y = 400; y >= 400 - SCROLL_PX_PER_NOTCH * 3; y -= 10) {
      r.move(1, { x: 100, y })
      r.move(2, { x: 160, y })
    }
    r.up(1, { x: 100, y: 280 })
    r.up(2, { x: 160, y: 280 })
    const notches = out.reduce((n, g) => (g.kind === 'scroll' ? n + g.notches : n), 0)
    assert.equal(notches, 3)
    assert.ok(out.every((g) => g.kind === 'scroll'))
  })

  it('a pinch zooms the picture and acts on nothing', () => {
    const { out, r } = setup()
    r.down(1, { x: 150, y: 300 })
    r.down(2, { x: 250, y: 300 })
    r.move(1, { x: 150 - PINCH_SLOP_PX, y: 300 })
    r.move(2, { x: 250 + PINCH_SLOP_PX, y: 300 })
    r.up(1, { x: 110, y: 300 })
    r.up(2, { x: 290, y: 300 })
    assert.ok(out.length > 0 && out.every((g) => g.kind === 'zoom'))
  })

  it('a cancelled drag is dropped, not sent; a cancelled slide sends nothing more', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 0, y: 0 })
    clock.advance(TRACKPAD_HOLD_MS)
    r.move(1, { x: 50, y: 0 })
    r.cancel(1)
    assert.deepEqual(out.at(-1), { kind: 'release', dragged: false })
    const before = out.length
    r.down(2, { x: 0, y: 0 })
    r.move(2, { x: 40, y: 0 })
    r.cancel(2)
    assert.equal(out.length, before + 1)
  })

  it('a pointer id reused mid-hold drops the hold first', () => {
    const { clock, out, r } = setup()
    r.down(1, { x: 0, y: 0 })
    clock.advance(TRACKPAD_HOLD_MS)
    r.down(1, { x: 5, y: 5 })
    assert.deepEqual(out, [{ kind: 'hold' }, { kind: 'release', dragged: false }])
  })
})

describe('pointerTravel', () => {
  it('a slow slide follows the picture scale; a fast one goes further, capped', () => {
    const slow = pointerTravel({ dx: 10, dy: 0, dt: 100 }, 3)
    const fast = pointerTravel({ dx: 40, dy: 0, dt: 16 }, 3)
    assert.ok(slow.dx >= 10 * 3 * 0.8 && slow.dx <= 10 * 3)
    assert.equal(fast.dx, 40 * 3 * 2.5)
    assert.equal(pointerTravel({ dx: 0, dy: -5, dt: 0 }, 2).dx, 0)
  })
})
