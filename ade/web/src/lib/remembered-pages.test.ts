// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from 'vitest'
import { registerExtPage } from '@/lib/ui-slots'
import type { RememberedRow } from '@/types/injectable-ui'
import { rememberedPage, rememberPage } from './remembered-pages'

const row = (name: string): RememberedRow => ({
  name,
  state: 'running',
  detail: 'Running',
})

describe('the rows a page leaves with the console', () => {
  afterEach(() => {
    vi.restoreAllMocks()
    localStorage.clear()
  })

  it('come back with the title of the page, and leave with null', () => {
    const off = registerExtPage({
      id: 'activity',
      title: 'Activity',
      scope: 'x',
      path: 'x/page.js',
      render: () => null,
    })
    rememberPage('activity', { title: 'Machine', at: 5, rows: [row('Agent')] })
    off()
    expect(rememberedPage('activity')).toEqual({
      label: 'Activity',
      title: 'Machine',
      at: 5,
      rows: [row('Agent')],
    })
    expect(rememberedPage('other')).toBeNull()
    rememberPage('activity', null)
    expect(rememberedPage('activity')).toBeNull()
  })

  it('are at most 50, and at most 32 KiB', () => {
    const many = (name: string) =>
      Array.from({ length: 80 }, (_, i) => row(`${i} ${name}`))
    rememberPage('a', { title: '', at: 1, rows: many('x') })
    expect(rememberedPage('a')?.rows).toHaveLength(50)
    rememberPage('a', {
      title: '',
      at: 1,
      rows: many('"'.repeat(500)).map((r) => ({
        ...r,
        detail: '"'.repeat(500),
      })),
    })
    const stored = localStorage.getItem('iii-ade:page:a') ?? ''
    expect(stored.length).toBeLessThanOrEqual(32 * 1024)
    expect(rememberedPage('a')?.rows.length).toBeGreaterThan(0)
  })

  it('drop what is not a row, and survive a broken or refused store', () => {
    rememberPage('a', {
      title: '',
      at: 1,
      rows: [row(''), { name: 'x', state: 'lost' } as never, row('Agent')],
    })
    expect(rememberedPage('a')?.rows).toEqual([row('Agent')])
    localStorage.setItem('iii-ade:page:a', '{')
    expect(rememberedPage('a')).toBeNull()
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('QuotaExceededError')
    })
    expect(() =>
      rememberPage('a', { title: '', at: 1, rows: [] }),
    ).not.toThrow()
  })
})
