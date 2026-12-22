/** What they did (D15). */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { ACTS, act, at, MAC, NOW, SANDBOX } from './data'
import { acme, app, called, KEEPS, read, visible, type World } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

async function did(
  params: Record<string, string> = {},
  world: World = acme(),
  options: Parameters<typeof app>[1] = {},
) {
  host = await app(world, options)
  await host.mount('did', params)
  await host.tick(10)
  return world
}
const shown = () => (host.prop('picture', 'file') as { payload: { id: string } }).payload.id
/** The place of amber among the catalogue's hues: a list's items come as the wire has them. */
const AMBER = 5
const rows = () =>
  host.items('rows') as { key: string; title: string; detail: string; hue: number; selected: boolean }[]

describe('what they did', () => {
  it('starts at the newest, near the place, with what came of it', async () => {
    await did()
    expect(read(host).slice(0, 2)).toEqual(['What they did', '13 actions'])
    expect(host.prop('title', 'text')).toBe('Clicked on the left')
    expect(host.prop('said', 'text')).toBe(', nothing changed, 3rd time')
    expect(shown()).toBe(`c2-1-${ACTS[0].id}a`)
    expect(host.prop('picture', 'point')).toMatchObject({ tone: 'attention' })
    expect((host.prop('picture', 'region') as number[])[2]).toBeCloseTo(0.5)
    await host.emit('side', 'select', [0])
    expect(shown()).toBe(`c2-1-${ACTS[0].id}b`)
  })

  it('a chip per computer, with how much was done on it', async () => {
    await did()
    const chips = ['c2-1', 'c1-1', 'c3-1'].map((c) => host.prop(`on-${c}`, 'text'))
    expect(chips).toEqual(['Sandbox 9', 'This Mac 3', 'packing-desk 1'])
    await host.press('on-c1-1')
    expect(host.prop('title', 'text')).toBe('Typed into “Count”')
    // An app's own buttons have no place on the screen: all of it is shown.
    expect([host.prop('picture', 'region'), host.prop('picture', 'point')]).toEqual([undefined, undefined])
    expect(rows().map((r) => r.title)).toEqual(['Typed into “Count”', 'Typed into “Delivery”', 'Pressed “Add a line”'])
  })

  it('opens at the act it was asked for', async () => {
    const asked = ACTS.find((a) => a.action === 'type') as { id: string }
    await did({ act: asked.id })
    expect(host.prop('title', 'text')).toBe('Typed 20 characters')
    expect(rows().find((r) => r.selected)?.key).toBe(asked.id)
    expect(JSON.stringify(host.tree())).not.toMatch(/"text":"[^"]*norte-/)
  })

  it('only what changed nothing', async () => {
    await did()
    expect(read(host)).toContain('Changed nothing 3')
    await host.press('nothing')
    expect(rows()).toHaveLength(3)
    expect(rows().every((r) => r.hue === AMBER && r.detail === 'Nothing changed')).toBe(true)
  })

  it('goes through them from the oldest, before and after, and stops at the newest', async () => {
    await did({ computer: 'c1-1' })
    await host.press('play')
    const [last, , first] = ACTS.filter((a) => a.computer === 'c1-1')
    expect(shown()).toBe(`c1-1-${first.id}b`)
    await host.tick(1100)
    expect(shown()).toBe(`c1-1-${first.id}a`)
    await host.tick(1100 * 4)
    expect(shown()).toBe(`c1-1-${last.id}a`)
    await host.tick(3000)
    expect(host.prop('play', 'label')).toBe('Go through them')
  })
})

describe('what stays', () => {
  it('says it is only in memory, and asks before anything is written', async () => {
    let asked = ''
    const world = await did({}, acme(), {
      ui: { confirm: (args: unknown) => (asked = (args as { message: string }).message) === '' },
    })
    expect(host.prop('keep-said', 'text')).toMatch(/only in memory/)
    await host.emit('keep-pictures', 'change', [true])
    expect(asked).toMatch(/written to the disk/)
    expect(called(host, 'computer::journal::keep')).toEqual([])
    expect(host.prop('keep-pictures', 'checked')).toBe(false)
    expect(world.keeps.picture_days).toBe(0)
  })

  it('keeps them for three days, and says where copies stay when it is turned off', async () => {
    await did({}, acme(), { ui: { confirm: () => true } })
    // A picture in memory goes with its node; one on the disk may be kept.
    expect(host.prop('picture', 'file')).not.toHaveProperty('key')
    await host.emit('keep-pictures', 'change', [true])
    expect(called(host, 'computer::journal::keep')).toEqual([{ picture_days: 3 }])
    expect(host.prop('picture', 'file')).toHaveProperty('key')
    expect(host.prop('keep-said', 'text')).toMatch(/3 days, at most 512 MB.*may hold its copy for up to 7 days/)
  })

  it('remembers nothing when it is told to, and again when it is asked', async () => {
    const world = await did({}, acme(), { ui: { confirm: () => true } })
    await host.press('forget')
    expect(world.acts).toEqual([])
    expect(read(host)).toContain('What they do is not remembered')
    await host.press('remember')
    expect(world.keeps.enabled).toBe(true)
    expect(read(host)).toContain('Nothing on the list from the last day')
  })

  it('an act whose pictures are gone says so', async () => {
    const [newest, ...rest] = ACTS
    await did({}, acme({ acts: [{ ...newest, before: undefined, after: undefined }, ...rest], keeps: KEEPS }))
    expect(visible(host, 'picture')).toBe(false)
    expect(read(host, 'no-picture')).toEqual(['No picture of the screen after this.'])
    expect(rows()[0]).toMatchObject({ title: 'Clicked on the left', detail: 'Nothing changed' })
    expect(at(14, 26)).toBe(newest.timestamp)
  })

  it('a list that was cut never says that it is all, or that nothing was done', async () => {
    const acts = Array.from({ length: 230 }, (_, i) => act(SANDBOX, NOW - i * 11_000, { action: 'click', x: 5, y: i }))
    const world = acme({ acts: [...acts, act(MAC, NOW - 3600_000, { action: 'press', keys: ['enter'] })] })
    host = await app(world)
    await host.mount('did')
    await host.tick(10)
    expect(host.find({ type: 'Page' }).props?.subtitle).toBe('200+ actions')
    host.dispose()
    host = await app(world)
    await host.mount('live', { session: 'c1' })
    await host.tick(10)
    expect(host.prop('quiet', 'text')).toBe('Nothing among the last ones.')
  })
})
