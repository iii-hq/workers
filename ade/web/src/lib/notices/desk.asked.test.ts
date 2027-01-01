import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import {
  behind,
  both,
  change,
  closeBrowser,
  emit,
  FakeNotification,
  harness,
  inFront,
  notice,
  openBrowser,
  START_MS,
  show,
  sounds,
  systemTitles,
  wait,
} from './testing'

beforeEach(openBrowser)
afterEach(closeBrowser)

/** Longer than a claim over the windows of a browser is remembered. */
const LATER_MS = 11 * 60_000
const ALL = { show_on: 'all' } as const

describe('N32: what is shown is confirmed', () => {
  it('for every console without a ring: the toast in front, silently', async () => {
    const window = await inFront()
    const asked = notice()
    show(asked, ALL)
    window.toasts()
    await wait(0)
    expect(harness.shown).toEqual([`n-a:${asked.revision}`])
    expect(sounds(window)).toEqual([])
  })

  it('for every console without a ring: the system notice behind another app', async () => {
    both()
    const window = await behind()
    const asked = notice()
    show(asked, ALL)
    await wait(0)
    expect(systemTitles()).toEqual(['A chat needs you'])
    expect(harness.shown).toEqual([`n-a:${asked.revision}`])
    expect(sounds(window)).toEqual([])
  })

  it('but not one that nobody could see or hear', async () => {
    const window = await behind()
    show(notice(), ALL)
    window.toasts()
    await wait(5_000)
    expect(harness.shown).toEqual([])
  })
})

describe('N18: asked again for the same revision', () => {
  it('in front: confirmed again, no second sound', async () => {
    const window = await inFront()
    const asked = notice()
    for (const pause of [10_000, LATER_MS, 0]) {
      show(asked)
      window.toasts()
      await wait(pause)
    }
    expect(window.toasts()).toEqual([asked])
    expect(sounds(window)).toHaveLength(1)
    expect(harness.shown).toHaveLength(3)
    expect(new Set(harness.shown).size).toBe(1)
  })

  it('behind another app, two windows: no second sound and no second banner', async () => {
    both()
    const windows = [await behind(), await behind()]
    const asked = notice()
    show(asked)
    await wait(LATER_MS)
    const before = harness.shown.length
    show(asked)
    await wait(5_000)
    expect(sounds(...windows)).toHaveLength(1)
    expect(FakeNotification.made).toBe(1)
    expect(harness.shown).toHaveLength(before + 1)
  })

  it('its system notice was closed by the person: it does not come up again', async () => {
    both()
    await behind()
    const asked = notice()
    show(asked)
    await wait(0)
    FakeNotification.up[0].close()
    await wait(LATER_MS)
    show(asked)
    await wait(5_000)
    expect(FakeNotification.made).toBe(1)
    expect(harness.shown).toHaveLength(2)
  })

  it('after a reload the browser still knows that it rang', async () => {
    const window = await inFront()
    const asked = notice()
    show(asked)
    window.toasts()
    await wait(LATER_MS)
    window.reload()
    await wait(START_MS)
    show(asked)
    window.toasts()
    await wait(0)
    expect(sounds(window)).toHaveLength(1)
    expect(harness.shown.length).toBeGreaterThan(1)
  })

  it('while the page is loading again: its system notice is up again all the same', async () => {
    both()
    const window = await behind()
    const asked = notice()
    show(asked)
    await wait(0)
    window.reload()
    show(asked)
    expect(systemTitles()).toEqual([])
    await wait(START_MS)
    expect(systemTitles()).toEqual(['A chat needs you'])
    expect(sounds(window)).toHaveLength(1)
  })

  it('then for every console without a ring: silent, and confirmed again', async () => {
    const window = await inFront()
    const asked = notice()
    show(asked)
    window.toasts()
    await wait(10_000)
    show(asked, ALL)
    window.toasts()
    await wait(0)
    expect(window.toasts()).toEqual([asked])
    expect(sounds(window)).toHaveLength(1)
    expect(harness.shown).toHaveLength(2)
  })

  it('news of the same chat rings as ever', async () => {
    const window = await inFront()
    show(notice())
    await wait(0)
    emit({
      op: 'show',
      notice: notice({ kind: 'failed' }),
      ring: harness.presents[0].device_id,
    })
    await wait(0)
    expect(sounds(window)).toEqual(['completed', 'failed'])
  })
})

describe('N18: the approval is given, a question still waits: other words, no news', () => {
  const asked = () => notice({ asks: 'approval' })
  const reworded = (was: ReturnType<typeof asked>) => ({
    ...was,
    asks: 'input' as const,
    revision: was.revision + 1,
  })

  it('closed by the person, it stays closed, also after a reload', async () => {
    const window = await inFront()
    const was = asked()
    show(was)
    window.notices.desk.dismiss(was)
    change(reworded(was))
    harness.open = [reworded(was)]
    window.reload()
    await wait(START_MS)
    expect(window.toasts()).toEqual([])
    // The next thing that waits is news again.
    const next = notice({ asks: 'input', revision: was.revision + 2 })
    show(next)
    expect(window.toasts()).toEqual([next])
  })

  it('learned only on a reconnect, it changes in its place', async () => {
    const window = await inFront()
    const was = asked()
    show(was)
    const [{ key }] = window.notices.desk.toasts()
    window.connection('reconnecting')
    harness.open = [reworded(was)]
    window.connection('connected')
    await wait(START_MS)
    expect(window.notices.desk.toasts()).toEqual([
      { key, notice: reworded(was) },
    ])
    expect(sounds(window)).toHaveLength(1)
  })

  it('asked to ring once more for it, it only confirms', async () => {
    const window = await inFront()
    const was = asked()
    show(was)
    await wait(1_000)
    show(reworded(was))
    window.toasts()
    await wait(1_000)
    expect(sounds(window)).toHaveLength(1)
    expect(window.toasts()).toEqual([reworded(was)])
    expect(harness.shown.at(-1)).toBe(`n-a:${was.revision + 1}`)
  })
})
