/** The bundle itself: its size, its pages and widgets, the catalogue it needs, and a clean run of every one of them. */
import { createTestHost } from '@iii-dev/native-ui/testing'
import { expect, inject, it } from 'vitest'
import { start } from './fake'

it('declares its pages and widgets, needing catalogue 5', async () => {
  const { host } = await start({ page: null })
  expect(host.ready.pages.map((page) => [page.name, page.modal])).toEqual([
    ['root', false],
    ['live', false],
    ['scope', false],
    ['key', false],
    ['search', true],
    ['new', true],
    ['pins', true],
  ])
  expect(host.ready.widgets?.map((widget) => [widget.id, widget.sizes])).toEqual([
    ['pin', ['S', 'M']],
    ['flags', ['M', 'L']],
    ['live', ['M', 'L']],
    ['breakdown', ['M', 'L']],
  ])
  expect(host.ready.catalog).toBe(5)
  await expect(createTestHost({ bundle: inject('bundle'), ns: 'state', catalog: 4 })).rejects.toThrow(/catalog 5/)
})

it('does not grow unnoticed', () => {
  // Past the SDK's 128 KiB warning: five boards and four widgets, about 75 KiB of it the SDK and Solid. It fails at 256.
  expect(inject('bundleBytes')).toBeLessThan(200 * 1024)
})

it('every page draws without a word to the host it should not say, wide or not, also with params it does not expect', async () => {
  for (const windowClass of ['compact', 'wide'] as const) {
    for (const page of ['root', 'live', 'scope', 'key', 'search', 'new', 'pins']) {
      for (const params of [undefined, { scope: 'orders', key: '4801' }, { scope: 5, key: null }]) {
        const { host } = await start({ page, params, env: { windowClass } })
        expect(host.violations).toEqual([])
        expect(host.errors).toEqual([])
        expect(host.logs.filter((line) => line.level !== 'debug' && line.level !== 'info')).toEqual([])
      }
    }
  }
})
