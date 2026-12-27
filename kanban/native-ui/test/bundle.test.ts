/** The bundle itself: under the size the iii apps take, its pages, catalogue 8. */
import { expect, inject, it } from 'vitest'
import { start } from './fake'

it('stays under 256 KiB and declares its pages, needing catalogue 8', async () => {
  expect(inject('bundleBytes')).toBeLessThan(256 * 1024)
  const { host } = await start({ mount: false })
  expect(host.ready.pages).toEqual([
    { name: 'root', modal: false, fullScreen: false },
    { name: 'ticket', modal: false, fullScreen: false },
    { name: 'new', modal: true, fullScreen: false },
    { name: 'new-project', modal: true, fullScreen: false },
    { name: 'text', modal: false, fullScreen: false },
    { name: 'pick', modal: false, fullScreen: false },
    { name: 'filters', modal: false, fullScreen: false },
    { name: 'releases', modal: false, fullScreen: false },
    { name: 'projects', modal: false, fullScreen: false },
  ])
  expect(host.ready.catalog).toBe(8)
})

it('an iii app that speaks only catalogue 7 does not run it ("Needs a newer iii app")', async () => {
  const { createTestHost } = await import('@iii-dev/native-ui/testing')
  await expect(createTestHost({ bundle: inject('bundle'), ns: 'kanban', catalog: 7 })).rejects.toThrow(/catalog 8/)
})
