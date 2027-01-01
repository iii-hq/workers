/** The bundle itself: under its own limit, its pages, its icons, catalogue 8. */
import { readdirSync, readFileSync } from 'node:fs'
import { ICONS } from '@iii-dev/native-ui'
import { expect, inject, it } from 'vitest'
import { start } from './fake'

it('stays under the size build.mjs gives it and declares its pages, needing catalogue 8', async () => {
  // Above the build's usual 256 KiB; the iii apps take 1 MiB.
  expect(inject('bundleBytes')).toBeLessThan(360_448)
  const { host } = await start({ mount: false })
  expect(host.ready.pages).toEqual([
    { name: 'root', modal: false, fullScreen: false },
    { name: 'ticket', modal: false, fullScreen: false },
    { name: 'project', modal: false, fullScreen: false },
    { name: 'new', modal: true, fullScreen: false },
    { name: 'new-project', modal: true, fullScreen: false },
    { name: 'milestone', modal: true, fullScreen: false },
    { name: 'day', modal: true, fullScreen: false },
    { name: 'text', modal: false, fullScreen: false },
    { name: 'pick', modal: false, fullScreen: false },
    { name: 'filters', modal: false, fullScreen: false },
    { name: 'releases', modal: false, fullScreen: false },
    { name: 'projects', modal: false, fullScreen: false },
    { name: 'inbox', modal: false, fullScreen: false },
    { name: 'team', modal: false, fullScreen: false },
    // Where the widgets lead.
  ])
  expect(host.ready.catalog).toBe(8)
  // Of the widgets, only the one for a conversation's Context asks for more.
  expect(host.ready.widgets?.filter((w) => Number(w.catalog) > 8).map((w) => w.id)).toEqual(['project'])
})

it('names only icons the catalogue has: the apps draw a square for the others', () => {
  const src = new URL('../src/', import.meta.url)
  const files = readdirSync(src, { recursive: true, encoding: 'utf8' }).filter((f) => /\.tsx?$/.test(f))
  const named = files.flatMap((f) =>
    [
      ...readFileSync(new URL(f, src), 'utf8').matchAll(
        /(?:[iI]con|name)(?:=|: )(?:\{[^}\n]*?\? )?'?"?([a-z][a-z0-9-]*)['"](?: : '([a-z0-9-]+)')?/g,
      ),
    ]
      .filter((m) => !m[0].startsWith('name:'))
      .flatMap((m) => [m[1], m[2]])
      .filter(Boolean),
  )
  expect(named.length).toBeGreaterThan(60)
  expect([...new Set(named)].filter((i) => !(ICONS as readonly string[]).includes(i))).toEqual([])
})

it('an iii app that speaks only catalogue 7 does not run it ("Needs a newer iii app")', async () => {
  const { createTestHost } = await import('@iii-dev/native-ui/testing')
  await expect(createTestHost({ bundle: inject('bundle'), ns: 'kanban', catalog: 7 })).rejects.toThrow(/catalog 8/)
})
