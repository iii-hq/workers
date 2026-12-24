/** One error (N17): what it said, the calls that led to it, and what sets it apart. */
import { describe, expect, it } from 'vitest'
import { read, world } from './fake'
import { on, shown, steps } from './kit'

const last = { id: 'grp_wh', error: 'occ_wh_0' }

describe('one error', () => {
  it('says what it said, and what led to it', async () => {
    const host = await on('error', last)
    expect(read(host).slice(0, 4)).toEqual([
      'Today at 11:30:26',
      'Error 86 of 86',
      'no reply in 30.2 s for KB-207',
      'inventory 2.3.1 · inventory::sync',
    ])
    expect(steps(host, 'chain')).toEqual(['cron::run', 'inventory::sync', 'GET /stock, after 30 s'])
    expect(host.prop('fields', 'value')).toMatchObject([{ items: 40, 'http.status': 504 }])
  })

  it('is set beside the first one ever, and the one before', async () => {
    const host = await on('error', last)
    expect(host.prop('versus', 'options')).toEqual(['From the first, 27 Nov', 'From the one before'])
    expect(host.prop('diff', 'before')).toMatchObject([{ items: 12, worker: '2.1.0' }])
    expect(host.prop('diff', 'after')).toMatchObject([{ items: 40, worker: '2.3.1' }])
    await host.select('versus', 1)
    expect(host.prop('diff', 'before')).toMatchObject([{ items: 40, worker: '2.3.1' }])
  })

  it('leads to the ones around it', async () => {
    const host = await on('error', last)
    expect(host.prop('newer', 'enabled')).toBe(false)
    await host.press('older')
    expect(read(host)[1]).toBe('Error 85 of 86')
    await host.press('newer')
    expect(read(host)[1]).toBe('Error 86 of 86')
  })

  it('of which only the words were kept says so, and where the whole first one is', async () => {
    const host = await on('error', { id: 'grp_wh', error: 'occ_wh_10' })
    expect(read(host, 'gone')[0]).toBe('Only what it said was kept')
    expect(shown(host, 'chain')).toBe(false)
    await host.press('to-first')
    expect(read(host)[1]).toBe('Error 1 of 86')
    expect(shown(host, 'chain')).toBe(true)
  })

  it('is large while it is short, and to be read when it is long', async () => {
    const short = await on('error', last)
    expect(short.prop('message', 'role')).toBe('display')
    short.dispose()
    const w = world()
    w.groups.wh.message = () => 'no reply, and then the whole answer of the server '.repeat(8)
    const long = await on('error', last, w)
    expect(long.prop('message', 'role')).toBe('heading')
  })

  it('is copied whole', async () => {
    const host = await on('error', last)
    await host.press('copy-all')
    const text = String(host.clipboard)
    expect(text).toContain('warehouse-api sent no reply · inventory 2.3.1')
    expect(text).toContain('What led to it:')
    expect(text).toContain('Its log:')
  })
})
