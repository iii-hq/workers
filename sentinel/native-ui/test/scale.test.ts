/**
 * As much as the worker answers: 300 problems, no two alike, with 20 KB of
 * words each. A step of the script over a quarter of a second ends the app
 * and its widgets with it: the host here stops one as the app does (its
 * QuickJS is some five times slower than the app's, for a slow phone).
 */
import { describe, expect, it } from 'vitest'
import { big, heavy } from './big'
import { called, changed, fails, read } from './fake'
import { cell, home, on, shown, tagged, WIDE } from './kit'

const SCREENS = [
  ['root', {}, {}],
  ['root', {}, WIDE],
  ['today', {}, {}],
  ['day', {}, {}],
  ['day', {}, WIDE],
  ['quiet', {}, {}],
  ['problem', { id: 'grp_b0' }, {}],
  ['problem', { id: 'grp_b0' }, WIDE],
  ['error', { id: 'grp_b0' }, {}],
  ['silence', { id: 'grp_b0' }, {}],
] as const

describe('300 different problems', () => {
  for (const [page, params, options] of SCREENS) {
    it(`open on ${page}${options === WIDE ? ', wide' : ''}, and take one more error`, async () => {
      const w = big()
      const host = await on(page, params, w, options)
      expect(shown(host, 'loading')).toBe(false)
      fails(host, w, 'b0')
      await changed(host, 'b0', 'occurrence')
      await host.tick(2500)
      expect(shown(host, 'notice')).toBe(false)
    })
  }

  it('are drawn some at a time, and a row stays while its problem does', async () => {
    const w = big()
    const host = await on('root', {}, w)
    const needs = () => tagged(host, 'need:').map((n) => [n.props?.testTag, n.id])
    const first = needs()
    expect(first).toHaveLength(8)
    await changed(host, 'b0', 'occurrence')
    await host.tick(2500)
    expect(needs()).toEqual(first)
    await host.press('needs-more')
    expect(needs().slice(0, 8)).toEqual(first)
    expect(needs()).toHaveLength(16)
  })

  it('stay found on a desk, the one picked with them', async () => {
    const host = await on('root', {}, big(), WIDE)
    for (let i = 0; i < 30; i++) await host.shortcut('j')
    const picked = tagged(host, 'pick:').filter((n) => n.props?.selected)
    expect(picked).toHaveLength(1)
  })

  it('are read on Home by every widget at once', async () => {
    const host = await home('need', 'L', {}, big())
    for (const [id, size] of [
      ['problem', 'L'],
      ['looking', 'S'],
      ['step', 'M'],
      ['hours', 'M'],
      ['silenced', 'M'],
      ['found', 'M'],
      ['today', 'XL'],
    ] as const)
      await host.mountWidget(id, {}, cell(size))
    await changed(host, 'b0')
    await host.tick(2500)
    expect(called(host, 'sentinel::groups::activity').filter((q) => q.from_ms && !q.group_ids)).toHaveLength(1)
  })
})

describe('an error of a megabyte', () => {
  const calls = { 'sentinel::evidence::get': () => heavy() as never }

  it('says its beginning, how much more there is, and is copied whole', async () => {
    const host = await on('error', { id: 'grp_b0' }, big(12), { calls })
    const said = String(host.prop('message', 'text'))
    expect(said.length).toBeLessThan(3_100)
    expect(read(host, 'message-left')).toEqual(['It goes on for 61,000 more letters. “Copy it all” has them.'])
    expect(String(host.prop('log', 'text')).length).toBeLessThan(50_100)
    await host.press('copy-all')
    expect(host.clipboard.at(-1)?.length).toBeGreaterThan(400_000)
    expect(host.clipboard.at(-1)).toContain(String((heavy() as { message: string }).message))
  })

  it('asks for the beginning of the others only', async () => {
    const host = await on('root', {}, big(12), { ...WIDE, calls })
    await host.select('tabs', 1)
    expect(called(host, 'sentinel::occurrences::list').every((q) => q.message_max_chars === 300)).toBe(true)
    await host.press('open-error')
    expect(shown(host, 'error-page')).toBe(true)
  })
})
