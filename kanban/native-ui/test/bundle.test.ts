/** The bundle itself: its size, its pages, catalogue 2. */
import { expect, inject, it } from 'vitest'
import { start } from './fake'

it('stays small and declares its pages, needing catalogue 2', async () => {
  // A little past the SDK's 128 KiB warning, with the inbox and the team's board. It fails at 256.
  expect(inject('bundleBytes')).toBeLessThan(150 * 1024)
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
  expect(host.ready.catalog).toBe(2)
})

it('an iii app that speaks only catalogue 1 does not run it ("Needs a newer iii app")', async () => {
  const { createTestHost } = await import('@iii-dev/native-ui/testing')
  await expect(createTestHost({ bundle: inject('bundle'), ns: 'kanban', catalog: 1 })).rejects.toThrow(/catalog 2/)
})
