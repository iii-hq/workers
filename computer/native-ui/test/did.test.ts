/** What they did (D15). */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { ACTS, act, at, MAC, NOW, SANDBOX } from './data'
import { acme, acts, app, called, KEEPS, read, visible, type World } from './fake'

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

  it('says what is not known, and why, and never that nothing changed', async () => {
    const more = (i: number, more: object) => act(SANDBOX, NOW - i * 11_000, { action: 'click', x: 5, y: i, ...more })
    const world = acme({
      acts: [
        more(1, { changed: undefined, unsure: 'next_act' }),
        more(2, { changed: undefined, unsure: 'moving' }),
        more(3, { changed: undefined, before: undefined }),
        more(4, { ok: false, changed: false }),
        more(5, { settled: false, changed: undefined }),
      ],
    })
    await did({}, world)
    expect(rows().map((r) => r.detail)).toEqual([
      'The next one came too soon to tell',
      'Too much moves by itself to tell',
      'No picture to compare',
      'The computer refused it',
      'Looking at the screen',
    ])
    expect(host.prop('said', 'text')).toBe(', the next one came too soon to tell')
    expect(rows()[3].hue).toBe(AMBER)
    expect(read(host).filter((t) => t.startsWith('Changed nothing'))).toEqual(['Changed nothing 1'])
    // A bar that was refused is no bar that was done.
    const tones = host.prop('bars', 'tones') as unknown[]
    const [refused, done] = [tones.filter(Boolean)[1], tones.filter(Boolean).at(-1)]
    expect(refused).not.toEqual(done)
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
    // The other computer's are read when somebody asks for them.
    expect(rows()).toHaveLength(200)
    host.dispose()
    host = await app(world)
    await host.mount('live', { session: 'c1' })
    await host.tick(10)
    expect(host.prop('quiet', 'text')).toBe('Nothing among the last ones.')
  })
})

describe('a day with more than fits here', () => {
  const COUNT = 950
  const long = () =>
    acme({
      acts: Array.from({ length: COUNT }, (_, i) =>
        act(i % 10 ? SANDBOX : MAC, NOW - i * 11_000, { action: 'click', x: i, y: i % 800 }),
      ),
    })
  const keys = () => rows().map((r) => r.key)
  const end = async () => {
    await host.emit('rows', 'endReached')
    await host.tick(10)
  }

  it('is gone through to its end and back, and never more than 300 are here', async () => {
    const world = await did({ computer: 'c2-1' }, long())
    const all = world.acts.filter((a) => a.computer === 'c2-1').map((a) => a.id)
    for (let i = 0; i < 12; i++) {
      await end()
      expect(rows().length).toBeLessThanOrEqual(300)
    }
    expect(keys()).toEqual(all.slice(-300))
    expect(host.prop('on-c2-1', 'text')).toBe('Sandbox 300+')
    const asked = called(host, 'computer::journal::list').length
    await end()
    expect(called(host, 'computer::journal::list')).toHaveLength(asked)
    for (let i = 0; i < 12 && visible(host, 'newer'); i++) {
      await host.press('newer')
      await host.tick(10)
      expect(rows().length).toBeLessThanOrEqual(300)
    }
    expect(keys()).toEqual(all.slice(0, 300))
    expect(visible(host, 'newer')).toBe(false)
  })

  it('what is done meanwhile comes on top while there is room, and waits when there is not', async () => {
    const world = await did({ computer: 'c2-1' }, long())
    await end()
    const before = keys().length
    const next = act(SANDBOX, NOW + 1000, { action: 'click', x: 1, y: 1 })
    await acts(host, world, next)
    expect(keys()[0]).toBe(next.id)
    expect(keys()).toHaveLength(before + 1)
    await end()
    expect(visible(host, 'newer')).toBe(true)
    const shown = keys()
    await acts(host, world, act(SANDBOX, NOW + 2000, { action: 'click', x: 1, y: 1 }))
    expect(keys()).toEqual(shown)
  })

  it('only what is done live never fills the app either', async () => {
    const world = await did({}, acme({ acts: [] }))
    for (let i = 0; i < 320; i++) await acts(host, world, act(SANDBOX, NOW + i * 1000, { action: 'click', x: i, y: 5 }))
    expect(rows()).toHaveLength(300)
    expect(host.find({ type: 'Page' }).props?.subtitle).toBe('300+ actions')
  })
})
