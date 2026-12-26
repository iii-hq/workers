import { describe, expect, it, vi } from 'vitest'
import { createSessionMarks } from './session-marks'

const marks = () =>
  createSessionMarks<{ v: number }>({
    of: (metadata) =>
      typeof metadata?.mark === 'number' ? { v: metadata.mark } : undefined,
    same: (a, b) => a.v === b.v,
  })
const session = (id: string, mark?: number) => ({
  session_id: id,
  metadata: mark === undefined ? {} : { mark },
})
const nothing = async () => {}
/** A call the test answers. */
function call() {
  let resolve = () => {}
  let reject = (_error: Error) => {}
  const run = vi.fn(
    () =>
      new Promise<void>((yes, no) => {
        resolve = yes
        reject = no
      }),
  )
  return { run, answer: () => resolve(), refuse: (e: Error) => reject(e) }
}
const turn = () => new Promise((resolve) => setTimeout(resolve))

describe('what the engine says', () => {
  it('goes by the time of an event, not by when it arrives', () => {
    const m = marks()
    expect(m.heard('a', { mark: 2 }, 20)).toBe(true)
    expect(m.heard('a', { mark: 1 }, 10)).toBe(true)
    expect(m.get('a')).toEqual({ v: 2 })
    m.heard('a', {}, 30)
    expect(m.get('a')).toBeUndefined()
  })

  it('says that two events of the same time can’t be ordered', () => {
    const m = marks()
    m.heard('a', { mark: 1 }, 10)
    expect(m.heard('a', { mark: 1 }, 10)).toBe(true)
    expect(m.heard('a', {}, 10)).toBe(false)
    expect(m.get('a')).toEqual({ v: 1 })
  })

  it('takes a read, also of a change it never heard of', () => {
    const m = marks()
    m.heard('a', { mark: 1 }, 10)
    m.read([session('a', 2)], m.begin())
    expect(m.get('a')).toEqual({ v: 2 })
    m.read([session('a')], m.begin())
    expect(m.get('a')).toBeUndefined()
  })

  it('does not take a read for what was heard since it began', () => {
    const m = marks()
    const began = m.begin()
    m.heard('a', { mark: 1 }, 10)
    m.read([session('a'), session('b', 3)], began)
    expect(m.get('a')).toEqual({ v: 1 })
    expect(m.get('b')).toEqual({ v: 3 })
  })

  it('does not let the older of two reads win because it came last', () => {
    const m = marks()
    const [older, newer] = [m.begin(), m.begin()]
    m.read([session('a', 2)], newer)
    m.read([session('a', 1)], older)
    expect(m.get('a')).toEqual({ v: 2 })
  })

  it('keeps the same object while it says the same, and tells nobody', () => {
    const m = marks()
    m.heard('a', { mark: 1 }, 10)
    const before = m.get('a')
    const told = vi.fn()
    m.subscribe(told)
    m.heard('a', { mark: 1 }, 20)
    m.read([session('a', 1)], m.begin())
    expect(m.get('a')).toBe(before)
    expect(told).not.toHaveBeenCalled()
    m.forget('a')
    expect(m.get('a')).toBeUndefined()
    expect(told).toHaveBeenCalledOnce()
  })
})

describe('what this tab asks for', () => {
  const want = (mark: number | undefined) =>
    new Map([['a', mark === undefined ? undefined : { v: mark }]])

  it('shows at once, over events that still say otherwise', async () => {
    const m = marks()
    const { run, answer } = call()
    const done = m.ask('a', want(1), run, nothing)
    expect(m.get('a')).toEqual({ v: 1 })
    m.heard('a', {}, 5)
    expect(m.get('a')).toEqual({ v: 1 })
    m.heard('a', { mark: 1 }, 10)
    answer()
    expect(await done).toEqual({})
    expect(m.get('a')).toEqual({ v: 1 })
  })

  it('goes back when the engine refuses, and hands on why', async () => {
    const m = marks()
    m.heard('a', { mark: 7 }, 1)
    const { run, refuse } = call()
    const look = async () => m.read([session('a', 7)], m.begin())
    const done = m.ask('a', want(1), run, look)
    const error = new Error('refused')
    refuse(error)
    expect(await done).toEqual({ error })
    expect(m.get('a')).toEqual({ v: 7 })
  })

  it('reads first: a call whose answer got lost may have gone through', async () => {
    const m = marks()
    const { run, refuse } = call()
    const look = async () => m.read([session('a', 1)], m.begin())
    const done = m.ask('a', want(1), run, look)
    refuse(new Error('timed out'))
    expect(await done).toEqual({})
    expect(m.get('a')).toEqual({ v: 1 })
  })

  it('runs an undo after the call it takes back, and shows the undo at once', async () => {
    const m = marks()
    const [first, second] = [call(), call()]
    const learn = (mark?: number) => async () =>
      m.read([session('a', mark)], m.begin())
    m.ask('a', want(1), first.run, learn(1))
    const undone = m.ask('a', want(undefined), second.run, learn())
    expect(m.get('a')).toBeUndefined()
    expect(second.run).not.toHaveBeenCalled()
    first.answer()
    await turn()
    // What the first call left behind doesn't show in between.
    expect(m.known('a')).toEqual({ v: 1 })
    expect(m.get('a')).toBeUndefined()
    expect(second.run).toHaveBeenCalledOnce()
    second.answer()
    expect(await undone).toEqual({})
    expect(m.get('a')).toBeUndefined()
  })

  it('follows another device that was later than the call', async () => {
    const m = marks()
    const { run, answer } = call()
    const done = m.ask('a', want(1), run, async () =>
      m.read([session('a', 9)], m.begin()),
    )
    m.heard('a', { mark: 1 }, 10)
    m.heard('a', { mark: 9 }, 11)
    answer()
    expect(await done).toEqual({})
    expect(m.get('a')).toEqual({ v: 9 })
  })
})
