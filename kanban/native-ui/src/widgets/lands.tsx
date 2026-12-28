/** When things land: a project's milestones on a line of time, or what is due next. */

import type { Part as RingPart } from '@iii-dev/native-ui'
import { Column, createMemo, defineWidget, For, Pin, Row, Show, Spine, Text, Timeline } from '@iii-dev/native-ui'
import { zoneOfDays } from '../api'
import { dateOf } from '../days'
import { plural } from '../format'
import type { ProjectRow } from '../overview'
import { Bar, How, Square } from '../pieces'
import { endWords, hueOfProject, milestoneHealth, milestoneWords, projectHealth, type When } from '../progress'
import {
  awayWords,
  axisOf,
  axisOfProject,
  linesOf,
  milestoneTracks,
  nextOf,
  projectTracks,
  withinLines,
} from '../timeline'
import { ABOUT, at, badgeTone, briefly, FIRST, Frame, Say, useHome, worksOf } from './frame'

/** A lane of the Timeline and one of its small form, the dates over them, and a row of what lands next. */
const LANE = 58
const SMALL = 24
const AXIS = 30
const NEXT = 38

/** All its tickets are done. */
const isOver = ({ parts, total }: { parts?: readonly RingPart[]; total?: number }) =>
  parts?.[0]?.state === 'done' && parts[0].value === total

function LandsView() {
  const home = useHome()
  const when = () => home.seen.when()
  const p = () => home.project()
  const works = createMemo(() => {
    const one = p()
    return one ? [one] : home.id() ? [] : worksOf(home.seen.answer() ?? ({ projects: [] } as never))
  })
  const next = createMemo(() => nextOf(works(), when()))
  /** A project's milestones have a lane each while they fit; every project, and more milestones, the small form. */
  const small = () => {
    const one = p()
    return !one || one.milestones.length * LANE > home.h() - AXIS
  }
  const lanes = () => Math.max(1, Math.floor(small() ? home.h() / SMALL : (home.h() - AXIS) / LANE))
  const time = () => home.size() === 'XL'
  /** The milestones on the lanes: from the one it is at on, or all of them. */
  const drawn = createMemo((): ProjectRow | undefined => {
    const one = p()
    if (!one) return undefined
    const current = one.milestones.findIndex((m) => m.state !== 'completed')
    const from = Math.max(0, Math.min(current < 0 ? one.milestones.length : current, one.milestones.length - lanes()))
    // As capsules: a lane of a widget is told at a glance, not ticket by ticket.
    const shown = one.milestones.slice(from, from + lanes()).map((m) => ({ ...m, tickets: null }))
    return { ...one, milestones: shown }
  })
  /** The lanes: a widget never scrolls, so only those that fit. */
  const tracks = createMemo(() => {
    if (!time()) return []
    const one = drawn()
    if (one) return milestoneTracks(one, when(), () => undefined)
    let left = home.h()
    return projectTracks(works().slice(0, lanes()), axisOf('quarter', when()), when(), () => [])
      .map((t) => ({ ...t, spans: withinLines(t.spans ?? [], 3, isOver) }))
      .filter((t) => {
        left -= linesOf(t.spans) * SMALL + 1
        return left >= 0
      })
  })
  const health = () => {
    const one = p()
    return one && projectHealth(one)
  }
  const badge = () => {
    const [one, how] = [p(), health()]
    if (!one || !how) {
      if (!time()) return undefined
      const [some, all] = [tracks().length, plural(works().length, 'project')]
      return some < works().length ? `${some} of ${all}` : all
    }
    const lands = one.lands ? `Lands ${endWords(when(), one.lands.at)}` : ''
    return !lands ? how.text : how.tone === 'muted' ? lands : `${lands}, ${how.text}`
  }
  const none = () =>
    works().some((x) => x.milestones.length)
      ? 'Every milestone is completed'
      : p()
        ? FIRST
        : 'No milestone has a date yet'
  return (
    <Frame
      tag="lands"
      seen={home.seen}
      title={p()?.name ?? (time() ? 'When it lands' : 'What lands next')}
      badge={time() || p() ? badge() : home.size() === 'L' ? 'every project' : undefined}
      tone={badgeTone(health()?.tone ?? 'default')}
      to={at(home.id(), 'timeline')}
    >
      {() => (
        <Show
          when={time() ? works().some((x) => x.milestones.length) : next().length}
          fallback={<Say tag="none-lands" words={none()} icon="milestone" />}
        >
          <Show when={time()} fallback={<Next next={next()} when={when()} w={home.w()} h={home.h()} plain={!!p()} />}>
            <Timeline
              testTag="time"
              weight={1}
              dense={small()}
              labelWidth={small() ? 168 : undefined}
              {...(drawn() ? axisOfProject(drawn()?.milestones ?? [], when()) : axisOf('quarter', when()))}
              zone={zoneOfDays()}
              now
              nowLabel="Today"
              tracks={tracks()}
            />
          </Show>
        </Show>
      )}
    </Frame>
  )
}

/** The open milestones by the day they are due, as many as there is room for. */
function Next(props: { next: ReturnType<typeof nextOf>; when: When; w: number; h: number; plain: boolean }) {
  const rows = () => Math.max(1, Math.min(props.next.length, Math.floor((props.h + 12) / (NEXT + 12))))
  const gap = () => (rows() > 1 ? Math.max(12, Math.min(20, Math.floor((props.h - rows() * NEXT) / (rows() - 1)))) : 12)
  const full = () => props.w >= 360
  return (
    <Spine
      testTag="next"
      weight={1}
      gap={gap()}
      items={props.next.slice(0, rows()).map(({ day }) => ({
        label: day === null ? 'No date' : dateOf(day, props.when.today),
        detail: day === null ? undefined : awayWords(day, props.when.today),
      }))}
    >
      <For each={props.next.slice(0, rows())}>
        {({ project, milestone: m }) => {
          const health = () => milestoneHealth(m, props.when)
          return (
            <Column testTag={`next-${m.id}`} gap={7} padding={[2, 0]} a11yLabel={milestoneWords(m, props.when)}>
              <Row gap={7}>
                <Show when={!props.plain} fallback={<Pin n={m.n} hue={hueOfProject(project)} size={16} />}>
                  <Square hue={hueOfProject(project)} label={project.name} />
                </Show>
                <Text role="smallStrong" weight={1} maxLines={1}>
                  {m.name}
                </Text>
                <How health={full() ? health() : { ...health(), text: briefly(health(), m.off_days) }} />
              </Row>
              <Bar counts={m.counts} hue={hueOfProject(project)} />
            </Column>
          )
        }}
      </For>
    </Spine>
  )
}

export const lands = defineWidget({
  title: 'When it lands',
  icon: 'calendar',
  blurb:
    'The deadlines: a project’s timeline with the day it lands at this pace, or what is due next in every project.',
  sizes: ['M', 'L', 'XL'],
  size: 'L',
  params: ABOUT,
  view: LandsView,
})
