/** The bundle itself: small, and declaring its pages. */
import { expect, inject, it } from 'vitest'
import { start } from './fake'

it('stays under 176 KiB (the build fails at 256) and declares its pages', async () => {
  expect(inject('bundleBytes')).toBeLessThan(176 * 1024)
  const { host } = await start({ mount: false })
  expect(host.ready.pages).toEqual([
    { name: 'root', modal: false, fullScreen: false },
    { name: 'console', modal: false, fullScreen: false },
    { name: 'network', modal: false, fullScreen: false },
    { name: 'history', modal: false, fullScreen: false },
    { name: 'recordings', modal: false, fullScreen: false },
    { name: 'recording', modal: false, fullScreen: false },
  ])
  expect(host.ready.catalog).toBe(1)
})
