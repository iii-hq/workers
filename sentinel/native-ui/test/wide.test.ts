/** The same on a wide window (N18): the problems beside the one picked, and the day in lanes. */
import { HostError } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { at, NOW } from './data'
import { called, changed, read, world } from './fake'
import { on, shown, steps, WIDE } from './kit'

const wide = (w = world(), width = 1440) => on('root', {}, w, { env: { windowClass: 'wide', width, height: 900 } })
/** What the middle column shows. The pick outlives a page on purpose, so each test makes its own. */
const title = (host: Awaited<ReturnType<typeof wide>>) => read(host, 'desk-title')[0]

describe('the problems beside the one picked', () => {
  it('begins with the one that needs a person first', async () => {
    const host = await wide()
    expect(read(host, 'desk-hero')).toEqual(['2 problems need you'])
    expect(title(host)).toBe('SMTP 421 too many connections')
    expect(read(host, 'problems').filter((t) => /^[A-Z]{4,}\b(?! 421)/.test(t))).toEqual([
      'NEEDS YOU',
      'CAME WITH “warehouse-api sent no reply”',
      'ALSO OPEN',
      'SILENCED',
    ])
  })

  it('shows the one touched, its evidence and its errors, without leaving', async () => {
    const host = await wide()
    await host.press('pick:grp_wh')
    expect(title(host)).toBe('warehouse-api sent no reply')
    expect(host.prop('pick:grp_wh', 'selected')).toBe(true)
    expect(host.prop('tabs', 'options')).toEqual(['Evidence 4', 'Errors 86', 'History 4'])
    expect(read(host, 'evidence')).toContain('It asks for every item at once')
    await host.select('tabs', 1)
    expect(read(host, 'error-list').join(' ')).toContain('no reply in 30.2 s')
    // In the worker's zone and in the page's words, wherever the window is.
    expect(host.prop('picked-at', 'text')).toBe('Today at 11:30:26')
    await host.select('tabs', 2)
    expect(steps(host, 'past').join(' ')).toContain('Came back')
  })

  it('moves with the keys, and stops at the ends', async () => {
    const host = await wide()
    await host.press('pick:grp_smtp')
    await host.shortcut('k')
    expect(title(host)).toBe('SMTP 421 too many connections')
    await host.shortcut('j')
    expect(title(host)).toBe('warehouse-api sent no reply')
    await host.shortcut('k')
    expect(title(host)).toBe('SMTP 421 too many connections')
  })

  it('finds, and says when nothing does', async () => {
    const host = await wide()
    await host.type('query', 'stock')
    await host.tick(500)
    expect(read(host, 'desk-hero')).toEqual(['1 problem'])
    await host.type('query', 'zzz')
    await host.tick(500)
    expect(read(host, 'desk-hero')).toEqual(['No problem says that'])
    await host.type('query', '')
    await host.tick(500)
    expect(read(host, 'desk-hero')).toEqual(['2 problems need you'])
  })

  it('keeps the one just silenced in place, with its way back', async () => {
    const host = await wide()
    await host.press('pick:grp_smtp')
    await host.press('silence')
    await host.press('silence-some')
    expect(called(host, 'sentinel::groups::ignore')).toEqual([
      { group_id: 'grp_smtp', rule: { kind: 'occurrences', count: 50 } },
    ])
    await changed(host, 'smtp')
    expect(read(host, 'desk-hero')).toEqual(['1 problem needs you'])
    expect(shown(host, 'pick:grp_smtp')).toBe(true)
    expect(title(host)).toBe('SMTP 421 too many connections')
  })

  it('on a narrower one puts the errors and the history under the cause', async () => {
    const host = await wide(world(), 1000)
    await host.press('pick:grp_wh')
    expect(shown(host, 'tabs')).toBe(false)
    expect(shown(host, 'errors')).toBe(true)
    expect(shown(host, 'history')).toBe(true)
  })

  it('with nothing waiting says for how long, beside what is still open', async () => {
    const w = world()
    for (const id of ['smtp', 'wh', 'stock', 'gave', 'reset']) w.groups[id].row.status = 'resolved'
    const host = await wide(w)
    expect(read(host, 'desk-hero')).toEqual(['Nothing needs you'])
  })
})

describe('the day in lanes', () => {
  const lanes = async (w = world()) => {
    const host = await on('day', {}, w, WIDE)
    await host.select('range', 1)
    return host
  }
  type Track = { id: string; label: string; detail: string; muted?: boolean; marks: { at: number }[] }

  it('says which began together, and draws an error where it happened', async () => {
    const host = await lanes()
    expect(read(host, 'lanes-hero')).toEqual(['Three began together. Another one is still going.'])
    const tracks = host.prop('lanes', 'tracks') as Track[]
    expect(tracks.slice(0, 2).map((t) => t.label)).toEqual([
      'SMTP 421 too many connections',
      'warehouse-api sent no reply',
    ])
    expect(tracks[0].marks).toHaveLength(9)
    expect(read(host, 'together')).toEqual(['10:45 to 11:31, three problems began'])
    expect(host.prop('lanes', 'highlights')).toMatchObject([{ at: at(0, 10, 45) }])
  })

  it('leaves the silenced ones out when asked', async () => {
    const host = await lanes()
    const many = (host.prop('lanes', 'tracks') as Track[]).length
    // Muted: they are not what the day is about.
    expect((host.prop('lanes', 'tracks') as Track[]).filter((t) => t.muted).map((t) => t.id)).toEqual([
      'grp_addr',
      'grp_card',
      'grp_coupon',
    ])
    await host.toggle('silenced-too')
    expect((host.prop('lanes', 'tracks') as Track[]).length).toBe(many - 3)
    await host.toggle('silenced-too')
  })

  it('leaves the day most of a narrower window, and puts the lane picked under it', async () => {
    for (const [width, beside] of [
      [720, false],
      [900, false],
      [1040, true],
      [1440, true],
    ] as const) {
      const host = await on('day', {}, world(), { env: { windowClass: 'wide', width, height: 900 } })
      expect(shown(host, 'beside'), `${width}`).toBe(beside)
      expect(shown(host, 'below'), `${width}`).toBe(!beside)
      const names = Number(host.prop('lanes', 'labelWidth'))
      expect((width - names - (beside ? 332 : 0)) / width, `${width}`).toBeGreaterThan(0.4)
      expect(shown(host, beside ? 'open' : 'need:grp_smtp'), `${width}`).toBe(true)
    }
  })

  it('shows the lane picked beside, with what came around it', async () => {
    const host = await lanes()
    await host.select('lanes', 'grp_wh')
    expect(read(host, 'beside')).toContain('warehouse-api sent no reply')
    expect(read(host, 'beside-why')[1]).toBe('fairly sure')
    expect(read(host, 'around').join(' ')).toContain('Stock is too old, order held')
    await host.press('near:grp_stock')
    // One with another's cause says whose.
    expect(read(host, 'beside-why').join(' ')).toContain('It has the same cause as “warehouse-api sent no reply”')
    await host.select('lanes', 'grp_smtp')
  })

  it('has an axis of six hours, a day and a week', async () => {
    const host = await lanes()
    const span = () => Number(host.prop('lanes', 'to')) - Number(host.prop('lanes', 'from'))
    const today = span()
    await host.select('range', 0)
    expect(span()).toBeLessThan(today)
    await host.select('range', 2)
    expect(host.prop('lanes', 'from')).toBe(at(-6, 0))
    await host.select('range', 1)
  })

  it('without the hours of a newer worker says that they are missing', async () => {
    const host = await lanes(
      world({ broken: { 'sentinel::groups::activity': new HostError('function_not_found', 'function_not_found') } }),
    )
    expect(read(host, 'lanes-view').join(' ')).toContain('The hours are missing')
    expect(read(host, 'lanes-view').join(' ')).not.toContain('Nothing began together')
  })

  it('on a phone is one page, without the silenced', async () => {
    const host = await on('day')
    expect((host.prop('lanes', 'tracks') as Track[]).map((t) => t.id)).not.toContain('grp_addr')
    expect(host.prop('range', 'options')).toEqual(['Today', '7 days'])
    expect(host.prop('lanes', 'to')).toBeGreaterThan(NOW)
    await host.select('lanes', 'grp_wh')
    expect(shown(host, 'fix-it:grp_wh') || read(host, 'day').join(' ').includes('Came back')).toBe(true)
  })
})
