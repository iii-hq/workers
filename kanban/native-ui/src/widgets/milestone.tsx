/** A milestone: a block for each of its tickets, and whether it makes the day it is due. */

import {
  Blocks,
  Column,
  createMemo,
  defineWidget,
  type Hue,
  List,
  param,
  Road,
  Row,
  Show,
  Text,
  useWidget,
} from '@iii-dev/native-ui'
import { openTicket } from '../actions'
import { plural } from '../format'
import { useArchived, useOverview, useProjectOf } from '../home'
import type { Milestone, Overview, Part, Piece } from '../overview'
import { How, Tickets } from '../pieces'
import { hueOfProject, MOST_BLOCKS, milestoneSaid, type When } from '../progress'
import { afterWords } from '../ties'
import { nextOf } from '../timeline'
import { Ago } from '../ui'
import { ANY, at, badgeTone, Frame, listOf, putAway, Reading, Say, SPARE, shortly, worksOf } from './frame'

/** The most a square may have so that `n` of them fit in `w` by `h`, 6 to 26 dp: in one row while they can be of 16. */
export function sideOf(n: number, w: number, h: number): number {
  const fits = (side: number, height: number) => {
    const gap = side >= 20 ? 5 : side >= 16 ? 4 : 3
    const across = Math.floor((w - SPARE + gap) / (side + gap))
    return across > 0 && Math.ceil(n / across) * (side + gap) - gap <= height
  }
  for (let side = 26; side >= 16; side--) if (side <= h && fits(side, side)) return side
  for (let side = 26; side > 6; side--) if (fits(side, h)) return side
  return 6
}

/** What it is at, first: what waits, what is worked on, what is next. */
const ORDER: Record<Part, number> = { doing: 2, review: 3, todo: 4, done: 5 }
const placeOf = (t: Piece) => (t.ask ? 0 : t.live ? 1 : ORDER[t.stage])

function MilestoneView() {
  const w = useWidget()
  const id = () => (w.params() as { milestone?: string }).milestone ?? ANY
  const all = useOverview(() => '')
  const found = createMemo(() => {
    const o = all.answer()
    if (!o) return undefined
    if (id() === ANY) {
      const next = nextOf(worksOf(o), all.when())[0]
      return next && { p: next.project, m: next.milestone }
    }
    for (const p of o.projects) for (const m of p.milestones) if (m.id === id()) return { p, m }
    return undefined
  })
  /** Not in the answer: of a project that is archived, or gone. */
  const lost = useProjectOf(() => (all.answer() && !found() && id() !== ANY ? id() : null))
  const archived = useArchived(() => lost()?.project ?? null)
  const missing = () => {
    if (id() === ANY) return 'No milestone is open'
    const at = lost()
    return putAway(archived()) ?? at?.why ?? (at?.project === null ? 'This milestone is gone' : null)
  }
  /** The answer for every project leaves out the tickets of the large ones: its own has them. */
  const own = useOverview(() => {
    const f = found()
    return f && !f.m.tickets && f.m.counts.total ? f.p.id : null
  })
  const m = createMemo((): Milestone | undefined => {
    const f = found()
    return own.answer()?.projects[0]?.milestones.find((x) => x.id === f?.m.id) ?? f?.m
  })
  /** What is told of it is its own answer's, which may be the older of the two. */
  const seen = {
    ...all,
    since: () => all.since() ?? (own.answer() && !own.answer()?.partial ? own.since() : null),
  }
  const words = createMemo(() => {
    const it = m()
    return it && milestoneSaid(it, all.when())
  })
  const S = () => w.size() === 'S'
  return (
    <Frame
      tag="milestone"
      seen={seen}
      title={m()?.name}
      subtitle={S() ? undefined : words()?.count}
      badge={S() ? undefined : words()?.health.text}
      tone={badgeTone(words()?.health.tone ?? 'default')}
      to={at(found()?.p.id ?? '', 'pulse', m()?.id)}
    >
      {() => (
        <Show
          when={m()}
          fallback={
            <Show when={missing()} fallback={<Reading />}>
              {(words: () => string) => <Say tag="no-milestone" icon="milestone" words={words()} />}
            </Show>
          }
        >
          {(it: () => Milestone) => (
            <Told
              milestone={it()}
              hue={hueOfProject(found()?.p)}
              when={all.when()}
              size={w.size()}
              box={w.box()}
              working={(own.answer() ?? all.answer())?.working ?? []}
              needs={(own.answer() ?? all.answer())?.for_you ?? []}
              why={own.why()}
              reads={own.answer()?.partial ?? !own.answer()}
            />
          )}
        </Show>
      )}
    </Frame>
  )
}

function Told(props: {
  milestone: Milestone
  hue: Hue
  when: When
  size: string
  box: { w: number; h: number }
  working: Overview['working']
  needs: Overview['for_you']
  why: string | null
  reads: boolean
}) {
  const m = () => props.milestone
  const words = createMemo(() => milestoneSaid(m(), props.when))
  const large = () => props.size === 'L'
  /** The room of the squares: what its dates leave, or two or three rows with the tickets under them. */
  const room = () => (large() ? 54 : Math.max(12, props.box.h - (words().road ? 44 : 0) - 4))
  return (
    <Show
      when={props.size !== 'S'}
      fallback={
        <Column weight={1} justify="spaceBetween">
          <Row gap={8} align="end">
            <Text testTag="done" role="display">
              {String(m().counts.done)}
            </Text>
            <Column padding={[0, 0, 5, 0]}>
              <Text role="small" tone="muted">{`of ${m().counts.total}`}</Text>
            </Column>
          </Row>
          {/* The ring of a ticket that waits goes 3 dp past its block: the cell would cut it. */}
          <Column testTag="foot" gap={8} padding={[0, 0, 3, 0]}>
            <How health={{ ...words().health, text: shortly(words().health) }} />
            <Tickets milestone={m()} hue={props.hue} height={12} />
          </Column>
        </Column>
      }
    >
      <Column weight={1} gap={large() ? 14 : 0} justify={large() ? undefined : 'spaceBetween'}>
        <Column padding={[4, 0, 0, 0]}>
          <Tickets
            milestone={m()}
            hue={props.hue}
            side={m().counts.total > MOST_BLOCKS ? undefined : sideOf(m().counts.total, props.box.w, room())}
            opens
          />
        </Column>
        <Show when={words().road}>
          <Road
            testTag="road"
            label={words().road}
            hue={props.hue}
            from={m().start ?? undefined}
            due={m().due ?? undefined}
            lands={m().lands ?? undefined}
            words={{ due: words().due, lands: words().lands }}
          />
        </Show>
        <Show when={large()}>
          <Pieces {...props} />
        </Show>
      </Column>
    </Show>
  )
}

/**
 * The tickets still open, what waits first, since when somebody works on one, and what one comes after. `why`: they
 * couldn't be read; `reads`: they are still on their way. The answer for its project leaves them out where they are too
 * many for it.
 */
function Pieces(props: {
  milestone: Milestone
  hue: Hue
  working: Overview['working']
  needs: Overview['for_you']
  why: string | null
  reads: boolean
}) {
  const left = () => props.milestone.counts.total - props.milestone.counts.done
  const rows = listOf(() => {
    const since = new Map(props.working.map((w) => [w.ticket.id, w.since]))
    // What says more than what it comes after.
    const more = new Set([...since.keys(), ...props.needs.map((n) => n.ticket.id)])
    return (props.milestone.tickets ?? [])
      .filter((t) => t.stage !== 'done')
      .sort((a, b) => placeOf(a) - placeOf(b))
      .map((t) => {
        const after = t.ask || t.live || more.has(t.id) ? '' : afterWords(t.after)
        return {
          key: t.key,
          title: t.title,
          items: [{ state: t.stage }],
          asks: t.ask,
          after,
          follows: !!after,
          // Beside what it comes after, the title keeps its width and those words give way.
          share: after ? 0 : 1,
          timed: !t.ask && !!since.get(t.id),
          at: since.get(t.id) ?? 0,
        }
      })
  })
  const open = (row: { key: string }) => void openTicket(row.key)
  return (
    <Show
      when={left() > 0 && props.milestone.tickets}
      fallback={
        <Show when={props.milestone.counts.total}>
          <Show
            when={left() > 0}
            fallback={<Say tag="all-done" words="Every ticket is done" icon="circle-check" tone="success" />}
          >
            <Say
              tag="no-list"
              words={`${plural(left(), 'ticket')} left${props.why ? `. Which ones can't be read now: ${props.why}` : props.reads ? '. Reading which ones' : ''}`}
            />
          </Show>
        </Show>
      }
    >
      <List
        testTag="pieces"
        weight={1}
        fit
        source={rows}
        templates={[
          (r) => (
            <Row gap={10}>
              <Blocks size="square" side={12} label="" hue={props.hue} items={r.items as never} />
              <Text
                role="small"
                tone="default"
                weight={r.share as never}
                maxLines={1}
                padding={[6, 0]}
                text={r.title}
                onPress={open}
              />
              <Text role="small" tone="attention" visible={r.asks}>
                Asks you
              </Text>
              <Text
                role="small"
                tone="muted"
                align="end"
                weight={1}
                maxLines={1}
                visible={r.follows as never}
                text={r.after}
                onPress={open}
              />
              <Ago at={r.at as never} visible={r.timed as never} />
            </Row>
          ),
        ]}
      />
    </Show>
  )
}

export const milestone = defineWidget({
  title: 'A milestone',
  icon: 'milestone',
  blurb: 'A block for each ticket of a milestone, what is done, and whether it makes its due date.',
  sizes: ['S', 'M', 'L'],
  size: 'M',
  params: { milestone: param.from('kanban::milestone::options', { label: 'Milestone', default: ANY }) },
  view: MilestoneView,
})
