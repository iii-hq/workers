/**
 * The header: whatever the width and the view, what the page puts in the bar fits in it, on the host that draws it widest
 * too. A bar that is too full pushes the app's own button past the edge on an iPad, and squeezes it on Android.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { type Payload, start } from './fake'
import { programme } from './world'

/**
 * What the hosts draw, in dp, measured in the apps: the bar's own sides and gaps, and the widths of what is in it. Their
 * letters differ, and so do the sides of a segment (24 on Apple's, 28 on Android's, 16 on a computer).
 */
const HOSTS = {
  apple: { sides: 34, own: 40, three: 276, two: 126, spans: 158, views: 334 },
  android: { sides: 34, own: 40, three: 285, two: 135, spans: 168, views: 345 },
  desktop: { sides: 56, own: 0, three: 256, two: 110, spans: 146, views: 306 },
}
const FIELD = 220
const MAKE = { Ticket: 79, Project: 84 }
const ICON = 36
const GAP = 4
const LONG = 'Webhooks v2, the deliveries, their retries and everything that signs them'

type View = 'pulse' | 'timeline' | 'board' | 'list'

/** What the bar takes on `on`, from what is in it, and by how much the name and the views are over the row they share. */
function taken(host: TestHost, on: keyof typeof HOSTS): { bar: number; squeezed: number } {
  const sizes = HOSTS[on]
  const { actions = [], leading = [] } = host.tree()?.slots ?? {}
  const within = (nodes: typeof actions, target: Payload | string) =>
    nodes.flatMap((n) => host.findAll(target as string, { within: n.id }))
  const [name] = within(leading, 'header')
  // A long name is as wide as it is given, and the views stand after it in the same row.
  const [project] = within(leading, 'project-row')
  const views = within(leading, 'views-wide').length ? 8 + sizes.views : 0
  const row = Number(name.props?.width)
  const names = Number(project.props?.width ?? 0) + views
  const seen = (tag: string) => within(actions, tag).some((n) => n.props?.visible !== false)
  const make = within(actions, 'new-ticket-wide')[0]
  const picker = within(actions, 'group')[0] ?? within(actions, 'span')[0]
  const lanes = (picker?.props?.options as string[] | undefined)?.length
  const parts = [
    ...(picker ? [16 + (picker.props?.testTag === 'span' ? sizes.spans : lanes === 3 ? sizes.three : sizes.two)] : []),
    ...(seen('search') ? [FIELD] : []),
    ...['search-toggle', 'choose', 'new-ticket', 'board-menu'].filter(seen).map(() => ICON),
    ...(seen('new-ticket-wide') ? [MAKE[String(make.props?.text) as keyof typeof MAKE]] : []),
  ]
  const bar = sizes.sides + row + parts.reduce((all, dp) => all + dp + GAP, -GAP) + sizes.own
  return { bar, squeezed: Math.max(0, names - row) }
}

describe('the header', () => {
  const everywhere = async (windowClass: 'wide' | 'compact', from: number, to: number) => {
    const over: string[] = []
    for (const view of ['pulse', 'timeline', 'board', 'list'] as View[])
      for (const project of ['webhooks', '']) {
        const fake = programme()
        for (const p of fake.projects) p.name = LONG
        const { host } = await start({
          fake,
          env: { windowClass, width: to, platform: windowClass === 'wide' ? 'ipados' : 'ios' },
          storage: { view, filters: { projects: project ? [project] : [] } },
        })
        expect(host.prop('project', 'text')).toBe(project ? LONG : 'All projects')
        // What doesn't fit doesn't over the whole stretch in which only the name grows, 160 dp of it.
        for (let width = to; width >= from; width -= 5) {
          await host.env({ width })
          for (const on of Object.keys(HOSTS) as (keyof typeof HOSTS)[]) {
            const { bar, squeezed } = taken(host, on)
            if (!(bar <= width && squeezed === 0))
              over.push(`${on} ${view} ${project || 'all'} ${width}: ${bar}, ${squeezed}`)
          }
        }
        host.dispose()
      }
    return over
  }

  it('fits at every width of a window with room, in every view', async () => {
    expect(await everywhere('wide', 320, 1600)).toEqual([])
  }, 60_000)

  it('fits at every width of a phone', async () => {
    expect(await everywhere('compact', 320, 719)).toEqual([])
  }, 60_000)
})
