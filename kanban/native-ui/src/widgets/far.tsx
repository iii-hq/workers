/** How far a project is, or every one: the ring, and what it is made of. */

import {
  Blocks,
  Column,
  createMemo,
  defineWidget,
  For,
  type Hue,
  Icon,
  type IconName,
  type JSX,
  List,
  Pin,
  Ring,
  Row,
  Show,
  Text,
  Tiles,
  type Tone,
} from '@iii-dev/native-ui'
import { plural } from '../format'
import type { Counts, ProjectRow } from '../overview'
import { How, ProjectRing, Square } from '../pieces'
import {
  endWords,
  type Health,
  hueOfProject,
  MOST_ARCS,
  milestoneHealth,
  milestoneWords,
  partsOf,
  percentOf,
  projectHealth,
  type When,
} from '../progress'
import { ABOUT, at, briefly, FIRST, Frame, listOf, Say, SPARE, shortly, useHome, worksOf } from './frame'

interface Line {
  key: string
  /** Its number, or its project's colour. */
  n: number
  numbered: boolean
  plain: boolean
  hue: Hue
  name: string
  icon: IconName
  tone: Tone
  text: string
  words: string
}

const lineOf = (key: string, n: number, hue: Hue, name: string, health: Health, text: string, words: string): Line => ({
  key,
  n: Math.max(1, Math.min(999, n)),
  numbered: n > 0,
  plain: n <= 0,
  hue,
  name,
  icon: health.icon,
  tone: health.tone,
  text,
  words,
})

/** The milestones of a project from the one it is at on, or all of them while there is room: with their days in full, or in brief. */
function milestoneLines(p: ProjectRow, when: When, room: number, full: boolean): Line[] {
  const current = p.milestones.findIndex((m) => m.state !== 'completed')
  const from = Math.max(0, Math.min(current < 0 ? p.milestones.length : current, p.milestones.length - room))
  return p.milestones.slice(from).map((m) => {
    const health = milestoneHealth(m, when)
    const text = full ? health.text : briefly(health, m.state === 'active' || m.state === 'planned' ? m.off_days : null)
    return lineOf(m.id, m.n, hueOfProject(p), m.name, health, text, milestoneWords(m, when))
  })
}

const offOf = ({ state }: ProjectRow): number | null =>
  state.code === 'late' ? state.days : state.code === 'early' ? -state.days : null

const projectLines = (works: readonly ProjectRow[], full: boolean): Line[] =>
  works.map((p) => {
    const health = projectHealth(p)
    const words = `${p.name}, ${p.counts.done} of ${p.counts.total} done, ${health.text}`
    return lineOf(p.id, 0, hueOfProject(p), p.name, health, full ? health.text : briefly(health, offOf(p)), words)
  })

/** A line: 20 dp at least, more where there is room. */
const LINE = 20

const Lines = (props: { lines: readonly Line[]; h: number }) => {
  const lines = listOf(() => props.lines)
  const pad = () => Math.max(2, Math.min(6, Math.floor((props.h / Math.max(1, props.lines.length) - 16) / 2)))
  return (
    <List
      testTag="lines"
      weight={1}
      height={props.h}
      fit
      source={lines}
      templates={[
        (r) => (
          <Row gap={8} padding={[pad(), 0]} a11yLabel={r.words}>
            <Pin n={r.n as never} hue={r.hue as never} size={16} visible={r.numbered} />
            <Blocks
              size="square"
              side={10}
              label={r.name}
              hue={r.hue as never}
              items={[{ state: 'done' }]}
              visible={r.plain}
            />
            <Text role="smallStrong" weight={1} maxLines={1} text={r.name} />
            <Row gap={5}>
              <Icon name={r.icon} size={14} tone={r.tone as never} />
              <Text role="small" tone={r.tone as never} maxLines={1} text={r.text} />
            </Row>
          </Row>
        ),
      ]}
    />
  )
}

const sum = (works: readonly ProjectRow[]): Counts =>
  works.reduce(
    (all, { counts }) => ({
      done: all.done + counts.done,
      review: all.review + counts.review,
      doing: all.doing + counts.doing,
      todo: all.todo + counts.todo,
      total: all.total + counts.total,
    }),
    { done: 0, review: 0, doing: 0, todo: 0, total: 0 },
  )

/** How all of them go, in one line. */
function healthOf(works: readonly ProjectRow[]): Health {
  const late = works.filter((p) => p.state.code === 'late').length
  if (late) return { text: `${late} late`, tone: 'attention', icon: 'triangle-alert' }
  if (works.length && works.every((p) => p.state.code === 'done'))
    return { text: 'All done', tone: 'success', icon: 'circle-check' }
  return works.some((p) => p.state.code === 'early' || p.state.code === 'on_time')
    ? { text: 'None is late', tone: 'success', icon: 'circle-check' }
    : { text: 'No date yet', tone: 'muted', icon: 'clock' }
}

/** Every project as one ring, an arc for each. */
const RingOfAll = (props: { works: readonly ProjectRow[]; size: number }) => {
  const all = createMemo(() => sum(props.works))
  return (
    <Ring
      testTag="ring-all"
      label={`${plural(props.works.length, 'project')}, ${all().done} of ${all().total} done, ${healthOf(props.works).text}`}
      parts={partsOf(all())}
      total={Math.max(1, all().total)}
      arcs={props.works.slice(0, MOST_ARCS).map((p) => ({
        id: p.id,
        label: `${p.name}, ${p.counts.done} of ${p.counts.total} done`,
        parts: partsOf(p.counts),
        total: Math.max(1, p.counts.total),
      }))}
      hue="none"
      text={String(percentOf(all()))}
      unit="%"
      size={props.size}
    />
  )
}

function FarView() {
  const home = useHome()
  const works = createMemo(() => worksOf(home.seen.answer() ?? ({ projects: [] } as never)))
  const p = () => home.project()
  const counts = () => p()?.counts ?? sum(works())
  const health = () => {
    const one = p()
    return one ? projectHealth(one) : healthOf(works())
  }
  const working = () => {
    const o = home.seen.answer()
    return o ? o.working.length + o.left_out.working : 0
  }
  const S = () => home.size() === 'S'
  const ring = (size: number) => (
    <Show when={p()} fallback={<RingOfAll works={works()} size={size} />}>
      {(one: () => ProjectRow) => <ProjectRing project={one()} size={size} when={home.seen.when()} detail={false} />}
    </Show>
  )
  /** Beside the ring of a widget two cells wide. */
  const side = () => Math.min(108, home.h())
  const full = () => home.w() - side() >= 250
  const lines = createMemo(() => {
    const one = p()
    return one
      ? milestoneLines(one, home.seen.when(), Math.floor(home.h() / LINE), full())
      : projectLines(works(), full())
  })
  return (
    <Frame
      tag="far"
      seen={home.seen}
      title={p()?.name ?? 'Every project'}
      badge={
        home.size() === 'M'
          ? `${counts().done} of ${counts().total}`
          : home.size() === 'L' && working()
            ? plural(working(), 'agent')
            : undefined
      }
      to={at(home.id())}
    >
      {(o) => (
        <Show
          when={works().length || home.id()}
          fallback={<Say tag="no-project" words="No project yet" icon="folder" />}
        >
          <Show
            when={!S()}
            fallback={<FarSmall ring={ring} counts={counts()} health={health()} w={home.w()} h={home.h()} />}
          >
            <Show
              when={home.size() === 'L'}
              fallback={
                <Row gap={full() ? 18 : 14} weight={1}>
                  {ring(side())}
                  <Show when={lines().length} fallback={<Say tag="no-milestone" words={FIRST} icon="milestone" />}>
                    <Lines lines={lines()} h={home.h()} />
                  </Show>
                </Row>
              }
            >
              <Show when={p()} fallback={<Rings works={works()} week={o().this_week} w={home.w()} h={home.h()} />}>
                {(one: () => ProjectRow) => (
                  <Column weight={1} gap={14}>
                    <Row gap={18}>
                      {ring(120)}
                      <Column gap={4} weight={1}>
                        <Text testTag="count" role="strong">{`${counts().done} of ${counts().total} done`}</Text>
                        <How health={health()} />
                        <Show when={one().lands}>
                          {(lands: () => { at: number }) => (
                            <Text role="small" tone="muted">{`Lands ${endWords(home.seen.when(), lands().at)}`}</Text>
                          )}
                        </Show>
                      </Column>
                    </Row>
                    <Show
                      when={one().milestones.length}
                      fallback={<Say tag="no-milestone" words={FIRST} icon="milestone" />}
                    >
                      <Lines
                        lines={milestoneLines(one(), home.seen.when(), Math.floor((home.h() - 134) / LINE), true)}
                        h={home.h() - 134}
                      />
                    </Show>
                  </Column>
                )}
              </Show>
            </Show>
          </Show>
        </Show>
      )}
    </Frame>
  )
}

/** One cell: the ring and one short line under it, or beside it where it is wide enough for the numbers too. */
const FarSmall = (props: {
  ring: (size: number) => JSX.Element
  counts: Counts
  health: Health
  w: number
  h: number
}) => (
  <Show
    when={props.w >= 164}
    fallback={
      <Column weight={1} align="center" justify="spaceBetween">
        {props.ring(Math.min(108, props.h - 20))}
        <Text testTag="how" role="small" tone={props.health.tone} maxLines={1}>
          {shortly(props.health)}
        </Text>
      </Column>
    }
  >
    <Row gap={12} weight={1}>
      {props.ring(Math.min(96, props.h))}
      <Column gap={2} weight={1}>
        <Text role="strong">{String(props.counts.done)}</Text>
        <Text role="small" tone="muted">{`of ${props.counts.total}`}</Text>
        <Text testTag="how" role="small" tone={props.health.tone} maxLines={2}>
          {shortly(props.health)}
        </Text>
      </Column>
    </Row>
  </Show>
)

/** A ring for each project and, last, what was done this week. */
function Rings(props: { works: readonly ProjectRow[]; week: number; w: number; h: number }) {
  const wide = () => props.w >= 360
  const cells = () => 3 * Math.max(1, Math.floor((props.h + 8) / (wide() ? 124 : 118)))
  const all = () => props.works.length < cells()
  const shown = () => (all() ? props.works : props.works.slice(0, cells() - 1))
  const ids = () => shown().map((p) => p.id)
  return (
    <Tiles
      testTag="rings"
      weight={1}
      gap={8}
      ids={[...ids(), '@week']}
      layouts={[{ rows: [{ each: [...ids(), '@week'], min: Math.floor((props.w - SPARE - 16) / 3), grow: true }] }]}
    >
      <For each={shown()}>
        {(p) => (
          <Column align="center" justify="center" gap={6}>
            <ProjectRing project={p} size={wide() ? 88 : 72} detail={false} />
            <Row gap={6} width={-1} justify="center">
              <Show when={wide()}>
                <Square hue={hueOfProject(p)} size={8} />
              </Show>
              <Text role="small" tone="default" align="center" maxLines={wide() ? 1 : 2}>
                {p.name}
              </Text>
            </Row>
          </Column>
        )}
      </For>
      <Column align="center" justify="center" gap={2}>
        <Text testTag="week" role="display">
          {String(all() ? props.week : props.works.length - shown().length)}
        </Text>
        <Text role="small" tone="muted" align="center" maxLines={2}>
          {all() ? 'done this week' : 'more projects'}
        </Text>
      </Column>
    </Tiles>
  )
}

export const far = defineWidget({
  title: 'How far it is',
  icon: 'layers',
  blurb: 'The progress of a project as a ring, with its milestones and whether they are late. Or of every project.',
  sizes: ['S', 'M', 'L'],
  size: 'M',
  params: ABOUT,
  view: FarView,
})
