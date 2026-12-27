/**
 * An agent that may act on production has its Stop on the screen, whole, wherever it is said: on every page, as wide
 * as each device is, with the longest words that can stand before it. The words give way, and never the button.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, type Worker, worker } from './fake'
import { asked, asking, feed, hand, inProduction, watching, withHands } from './hands'
import type { Drawn } from './laid'
import { PAGES } from './pages'
import { type Stood, stands } from './stands'
import { at, iso, type Json, world } from './world'

let host: TestHost
afterEach(() => host.dispose())

/** What an iPad keeps down its side, out of the page. */
const SIDE = 80
const ios = (width: number, height: number) =>
  ({ platform: 'ios', windowClass: width < 600 ? 'compact' : 'wide', width, height }) as const
const ROOMS = {
  'the smallest phone': ios(320, 568),
  'a phone': ios(390, 844),
  'an iPad mini': ios(744 - SIDE, 1133),
  'an iPad': ios(834 - SIDE, 1194),
  'a large iPad': ios(1024 - SIDE, 1366),
  'an iPad on its side': ios(1194 - SIDE, 834),
  'the narrowest desk': ios(1080, 800),
  'a desk': { ...ios(1440, 900), platform: 'macos' } as const,
}
/** Not today, on the screen with the longest name, and none that the person's own device knows. */
const LET: Json[] = [
  { at: iso(at(-2, 14, 46)), reach: 'production', by: 'ide-ios-1', screen: 'apple', known_device: false },
]
const STRANGER = 'on iPhone or iPad, another device than the one that started it.'
const NAME = 'the-parcels-of-every-courier-in-town'
const atWork = (): Worker => {
  const rows = [
    hand({ given: LET, project: NAME }),
    asking({ id: 'hand-2', given: LET, project: NAME }),
    watching({ id: 'hand-3', given: LET, environment_id: 'shop-prod', cloud_project_id: 'shop', project: 'shop' }),
  ]
  const cloud = world()
  for (const p of cloud.projects) if (p.id === 'courier') p.name = NAME
  const w = withHands(worker(cloud), () => rows, { feed: () => feed([asked()]) })
  w.status = { ...w.status, production: inProduction(rows) }
  return w
}
const THEIRS: [string, Json][] = [
  ['agent', { id: 'hand-courier-7c1e' }],
  ['agent', { id: 'hand-2' }],
  ['agent', { id: 'hand-3' }],
]
const page = (): Drawn => [host.tree()].flat()[0] as unknown as Drawn
const isStop = (s: Stood) => s.node.props?.testTag === 'stop'

/** Each Stop on the page now on show, and what is wrong with it, or with the name of the page beside it. */
function look(width: number, wide: boolean, text: number): { stops: number; wrong: string[] } {
  const all = stands(page(), width, text, wide)
  const stops = all.filter(isStop)
  const name = all.find((s) => s.node.type === 'title')
  const wrong = stops.flatMap((s) =>
    s.from < 0 || s.to > width - 8 || s.to - s.from < s.needs - 0.01
      ? [`Stop from ${Math.round(s.from)} to ${Math.round(s.to)}, and it needs ${Math.round(s.needs)}`]
      : [],
  )
  if (stops.length && name && name.to - name.from < 100)
    wrong.push(`the page's name has ${Math.round(name.to - name.from)}`)
  return { stops: stops.length, wrong }
}

describe('Stop is whole inside the page', () => {
  for (const [name, env] of Object.entries(ROOMS))
    it(`on ${name}, ${env.width} wide`, async () => {
      const [shown, wrong] = [new Set<string>(), [] as string[]]
      for (const [i, [at, params]] of [...PAGES.filter(([p]) => p !== 'agent'), ...THEIRS].entries()) {
        if (i) host.dispose()
        host = await app(atWork(), { env })
        await host.mount(at, params as never)
        await host.tick(600)
        for (const text of [1, 1.3]) {
          const is = look(env.width, env.windowClass === 'wide', text)
          if (is.stops) shown.add(at)
          wrong.push(...is.wrong.map((x) => `${at} ${JSON.stringify(params)}, text ${text}: ${x}`))
        }
      }
      expect(wrong).toEqual([])
      // One more page that shows one is looked at too, and is said here.
      expect([...shown]).toEqual(['root', 'needs', 'agent'])
    })
  it('and in the bar it is the words before it that give way', async () => {
    for (const width of [1080, 1114, 1440]) {
      host = await app(atWork(), { env: { ...ios(width, 834) } })
      await host.mount('agent', { id: 'hand-2' })
      await host.tick(600)
      for (const text of [1, 1.3, 2]) {
        const all = stands(page(), width, text, true)
        const at = all.findIndex(isStop)
        const [stop, words] = [all[at], all.slice(0, at).filter((s) => s.node.type === 'Text')]
        const says = `${width}, text ${text}`
        // A second line would be under the bar's edge.
        const second = words.filter((s) => s.node.props?.text !== 'It may deploy to production.')
        expect(
          second.map((s) => s.node.props?.maxLines),
          says,
        ).toEqual([1, 1, 1])
        expect([Math.round(stop.to - stop.from), stop.to <= width - 8], says).toEqual([Math.round(stop.needs), true])
        expect(
          words.filter((s) => s.to > stop.from),
          says,
        ).toEqual([])
        const cut = words.filter((s) => s.to - s.from < s.needs - 0.01).map((s) => String(s.node.props?.text))
        // First what says which device, and only where that isn't enough the rest.
        if (cut.length) expect(cut[0], says).toBe(STRANGER)
        if (text === 2) expect(cut, says).not.toEqual([])
      }
      if (width < 1440) host.dispose()
    }
  })
})
