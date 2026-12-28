/** The bundle itself: under the size the iii apps take, its pages, catalogue 7. */
import { expect, inject, it } from 'vitest'
import { start } from './fake'

it('stays under 256 KiB and declares its pages, needing catalogue 7', async () => {
  expect(inject('bundleBytes')).toBeLessThan(256 * 1024)
  const { host } = await start({ mount: false })
  expect(host.ready.pages).toEqual([
    { name: 'root', modal: false, fullScreen: false },
    { name: 'ticket', modal: false, fullScreen: false },
    { name: 'new', modal: true, fullScreen: false },
    { name: 'text', modal: false, fullScreen: false },
    { name: 'pick', modal: false, fullScreen: false },
    { name: 'filters', modal: false, fullScreen: false },
    { name: 'releases', modal: false, fullScreen: false },
    { name: 'projects', modal: false, fullScreen: false },
    { name: 'inbox', modal: false, fullScreen: false },
    { name: 'team', modal: false, fullScreen: false },
  ])
  expect(host.ready.catalog).toBe(7)
})

it('an iii app that speaks only catalogue 6 does not run it ("Needs a newer iii app")', async () => {
  const { createTestHost } = await import('@iii-dev/native-ui/testing')
  await expect(createTestHost({ bundle: inject('bundle'), ns: 'kanban', catalog: 6 })).rejects.toThrow(/catalog 7/)
})
