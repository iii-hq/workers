/** Keeping one quiet, as a sentence (N16). */
import { describe, expect, it } from 'vitest'
import { DAY } from '../src/model/time'
import { at, NOW } from './data'
import { called, changed, read, world } from './fake'
import { on, shown } from './kit'

type Parts = (string | { id: string; text: string })[]
const sentence = (parts: unknown) => (parts as Parts).map((p) => (typeof p === 'string' ? p : `[${p.text}]`)).join(' ')

describe('a silence', () => {
  it('is a sentence, and what it means at the pace it has', async () => {
    const host = await on('silence', { id: 'grp_reset' })
    expect(sentence(host.prop('sentence', 'parts'))).toBe('Keep quiet until [it happens] [5 more times]')
    expect(read(host, 'means').slice(0, 3)).toEqual([
      'WHAT THAT MEANS',
      '1 a night until now',
      'You hear it again on Wednesday 23',
    ])
    // The silent stretch is drawn over the next ones.
    const [silent] = host.prop('ahead', 'highlights') as { at: number; for: number }[]
    expect(silent.at).toBe(NOW)
    expect(silent.at + silent.for).toBe(at(5, 3, 1))
  })

  it('says what a longer one means, by its buttons and its chips', async () => {
    const host = await on('silence', { id: 'grp_reset' })
    await host.press('more')
    expect(sentence(host.prop('sentence', 'parts'))).toContain('[6 more times]')
    expect(read(host, 'means')).toContain('You hear it again on Thursday 24')
    await host.press('count-20')
    expect(sentence(host.prop('sentence', 'parts'))).toContain('[20 more times]')
    expect(host.prop('ahead', 'to')).toBeGreaterThan(NOW + 5 * DAY)
  })

  it('until a new version, or for good', async () => {
    const host = await on('silence', { id: 'grp_reset' })
    await host.select('sentence', 'rule')
    await host.press('rule-version_change')
    expect(sentence(host.prop('sentence', 'parts'))).toBe('Keep quiet until [a new version] of backup runs')
    expect(read(host, 'means')).toContain('You hear it again after 1.4.0')
    await host.press('rule-forever')
    expect(sentence(host.prop('sentence', 'parts'))).toBe('Keep quiet [for good]')
    await host.press('save')
    expect(called(host, 'sentinel::groups::ignore')).toEqual([{ group_id: 'grp_reset', rule: { kind: 'forever' } }])
  })

  it('is said, with its way back', async () => {
    const host = await on('silence', { id: 'grp_reset' })
    await host.press('save')
    await changed(host, 'reset')
    expect(read(host, 'saved')[0]).toBe('Silenced')
    await host.press('saved-undo')
    expect(called(host, 'sentinel::groups::undo')).toEqual([{ group_id: 'grp_reset' }])
    await changed(host, 'reset')
    expect(shown(host, 'saved')).toBe(false)
    expect(shown(host, 'save')).toBe(true)
  })

  it('that the worker does not take back stands, and is not said to be heard again', async () => {
    const w = world()
    const host = await on('silence', { id: 'grp_reset' }, w)
    await host.press('save')
    await changed(host, 'reset')
    // Something else happened to it since.
    w.before = {}
    await host.press('saved-undo')
    expect(host.toasts.at(-1)).toMatchObject({ kind: 'error' })
    await changed(host, 'reset')
    expect(w.groups.reset.row.status).toBe('ignored')
    expect(read(host, 'saved')[0]).toBe('Silenced')
    expect(shown(host, 'save')).toBe(false)
  })

  it('that stands is changed, and only to another', async () => {
    const host = await on('silence', { id: 'grp_addr' })
    expect(sentence(host.prop('sentence', 'parts'))).toContain('[50 more times]')
    expect(host.prop('save', 'enabled')).toBe(false)
    await host.press('count-10')
    expect(host.prop('save', 'enabled')).toBe(true)
    await host.press('save')
    expect(called(host, 'sentinel::groups::ignore')).toEqual([
      { group_id: 'grp_addr', rule: { kind: 'occurrences', count: 10 } },
    ])
  })

  it('without a version does not offer to wait for one', async () => {
    const w = world()
    w.groups.reset.row.last_version = undefined
    const host = await on('silence', { id: 'grp_reset' }, w)
    await host.select('sentence', 'rule')
    expect(shown(host, 'rule-version_change')).toBe(false)
  })
})
