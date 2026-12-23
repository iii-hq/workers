/**
 * The first page on a wide window (N18): every problem in a column, the one
 * picked beside it, and what it stands on, its errors and its past in a third
 * column where there is room for it.
 */

import {
  Column,
  createEffect,
  createMemo,
  createRoot,
  createSignal,
  Divider,
  iii,
  ListRow,
  onCleanup,
  Row,
  Scroll,
  Show,
  Text,
  untrack,
  useContext,
} from '@iii-dev/native-ui'
import type { Problem } from '../model/api'
import { dailyOf, hoursOf } from '../model/hours'
import { isLooking, type Card as ProblemCard } from '../model/problems'
import { count } from '../model/time'
import { rowLine, silentLine, workerOf } from '../model/words'
import { card, clock, done, hero, hueOf, month, now, OnScreen, reading, view } from '../store'
import { Many, Section, SilenceSheet, Standing, silentCount, useSteady } from '../ui'
import { Tabs } from './beside'
import { Actions, Body, History, hero as heroOfOne, LastErrors, Missing, useSubject } from './problem'
import { Quiet } from './quiet'
import { type Asked, FoundMore, idOf } from './today'

/** Where the third column has room, and the middle keeps enough to read. */
const THREE = 1180

const [picked, setPicked] = createSignal<string | null>(null)
/** On screen now: then nothing but the person changes the one shown. */
const [open, setOpen] = createSignal(false)
/**
 * The first that needs a person, while none was picked. It stays when another
 * ranks before it, and when it was closed or silenced: its buttons are under
 * a hand. Only with nothing left that waits does it make room for the quiet.
 */
const first = createRoot(() =>
  createMemo<string>((was) => {
    const waits = [...view().needs, ...view().looking]
    return open() && was && waits.length && card(was) ? was : (waits[0]?.problem.id ?? '')
  }, ''),
)
/** What was picked, else the first. */
export const shownId = (): string => picked() ?? first()
/** To act on the one shown is to pick it, and so is to go elsewhere from it: the way back leads to it. */
export const hold = (): void => {
  const id = untrack(shownId)
  if (id) setPicked(id)
}

interface Group {
  tag: string
  title: string
  rows: ProblemCard[]
}

/** The groups of the first page, or what was found; and those just decided on. */
export function groupsOf(found: readonly ProblemCard[] | null): Group[] {
  if (found) return [{ tag: 'found', title: 'FOUND', rows: [...found] }]
  const v = view()
  const just = new Set(done().map((d) => d.id))
  const now_ = [...v.closed, ...v.silenced].filter((c) => just.has(c.problem.id))
  return [
    { tag: 'needs', title: 'NEEDS YOU', rows: v.needs },
    { tag: 'looking', title: 'AN AGENT IS LOOKING', rows: v.looking },
    ...v.with.map((w) => ({
      tag: `with:${w.head.problem.id}`,
      title: `CAME WITH “${w.head.problem.title}”`,
      rows: w.rows,
    })),
    { tag: 'also', title: 'ALSO OPEN', rows: v.also },
    { tag: 'just', title: 'JUST NOW', rows: now_ },
    { tag: 'noise', title: 'NOT WORTH A LOOK', rows: v.noise },
    { tag: 'silenced', title: 'SILENCED', rows: v.silenced.filter((c) => !just.has(c.problem.id)) },
    { tag: 'closed', title: 'CLOSED', rows: v.closed.filter((c) => !just.has(c.problem.id)) },
  ].filter((g) => g.rows.length)
}

/** Moves the pick to the next problem of the column, or the one before. */
export function step(found: readonly ProblemCard[] | null, by: 1 | -1): void {
  const all = groupsOf(found).flatMap((g) => g.rows.map((c) => c.problem.id))
  if (!all.length) return
  const at = all.indexOf(shownId())
  setPicked(all[at < 0 ? 0 : Math.min(all.length - 1, Math.max(0, at + by))])
}

export function Desk(props: { found: readonly ProblemCard[] | null; asked: Asked }) {
  const subject = useSubject(shownId, setPicked)
  const onScreen = useContext(OnScreen)
  const three = () => iii.env.width === 0 || iii.env.width >= THREE
  const [tab, setTab] = createSignal(0)
  const [piece, setPiece] = createSignal(0)
  const [silencing, setSilencing] = createSignal<Problem | null>(null)
  createEffect(() => {
    shownId()
    setTab(0)
    setPiece(0)
  })
  createEffect(() => {
    // Another page came over it. A window out of sight is no pick.
    if (!onScreen()) hold()
    setOpen(iii.env.visible && onScreen())
  })
  // Not in the effect: it would let go of the one shown before that is picked.
  onCleanup(() => setOpen(false))
  const steady = useSteady(shownId, picked)
  const said = () => heroOfOne(subject.card() as ProblemCard, subject.news())
  return (
    <Row weight={1} align="stretch" testTag="desk">
      <Scroll width={three() ? 320 : 288}>
        <Column gap={20} padding={[16, 0, 24, 0]} testTag="problems">
          <Text role="heading" padding={[0, 16]} testTag="desk-hero">
            {props.found
              ? props.found.length
                ? count(props.found.length, 'problem')
                : props.asked.state === 'done'
                  ? 'No problem says that'
                  : props.asked.state === 'few'
                    ? 'Type a little more'
                    : 'None of those here'
              : hero().title}
          </Text>
          <Many of={groupsOf(props.found)} id={(g) => g.tag} testTag="groups">
            {(g) => (
              <Section testTag={g().tag} title={g().title} rows>
                <Column>
                  <Many of={g().rows} id={idOf} testTag={g().tag} keep={shownId()}>
                    {(c) => <DeskRow card={c()} />}
                  </Many>
                </Column>
              </Section>
            )}
          </Many>
          <Show when={props.found} fallback={<Left />}>
            <FoundMore asked={props.asked} />
          </Show>
        </Column>
      </Scroll>
      <Divider vertical />
      <Show
        when={shownId()}
        fallback={
          <Scroll weight={1}>
            <Quiet bare />
          </Scroll>
        }
      >
        <Show
          when={subject.card()}
          fallback={
            <Column weight={1}>
              <Missing subject={subject} />
            </Column>
          }
        >
          <Scroll weight={1}>
            <Column gap={24} padding={[16, 4, 32, 4]} testTag="middle">
              <Column gap={10} padding={[0, 16]}>
                <Standing
                  card={subject.card() as ProblemCard}
                  end={
                    <Text role="small" tone="muted" maxLines={1}>
                      {[subject.card()?.problem.worker, subject.card()?.problem.fn].filter(Boolean).join(' · ')}
                    </Text>
                  }
                />
                <Text role="display" selectable testTag="desk-title">
                  {subject.card()?.problem.title ?? ''}
                </Text>
                <Text tone="secondary" testTag="desk-says" visible={!isLooking(subject.card() as ProblemCard)}>
                  {`${said().title}. ${said().line}`}
                </Text>
                <Actions
                  subject={subject}
                  inline
                  steady={steady()}
                  onSilence={() => setSilencing(subject.card()?.problem ?? null)}
                />
              </Column>
              <Body
                subject={subject}
                bare
                onPick={
                  three()
                    ? (i) => {
                        setTab(0)
                        setPiece(i)
                      }
                    : undefined
                }
              />
              <Show when={!three()}>
                <LastErrors subject={subject} />
                <History subject={subject} />
              </Show>
            </Column>
          </Scroll>
          <Show when={three()}>
            <Divider vertical />
            <Column width={400}>
              <Tabs subject={subject} tab={tab()} onTab={setTab} piece={piece()} />
            </Column>
          </Show>
        </Show>
      </Show>
      <SilenceSheet of={silencing()} onClose={() => setSilencing(null)} />
    </Row>
  )
}

/** What the reading left out. */
function Left() {
  const said = () => {
    const r = reading()
    const older = [
      ...(r?.more ? [count(r.more, 'open one')] : []),
      ...(r?.moreSilenced ? [`${r.moreSilenced} silenced`] : []),
    ]
    return older.length ? `And ${older.join(' and ')}, older. Search finds them.` : null
  }
  return (
    <Text testTag="more" role="small" tone="muted" padding={[0, 16]} visible={!!said()}>
      {said() ?? ''}
    </Text>
  )
}

function DeskRow(props: { card: ProblemCard }) {
  const p = () => props.card.problem
  const silent = () => p().status === 'ignored'
  const line = () => {
    if (silent()) return silentLine(props.card)
    if (p().status === 'resolved')
      return `${workerOf(props.card)} · closed${p().untilVersion ? ' until a new version' : ''}`
    if (props.card.going) return `${p().worker} · still going`
    if (props.card.back) return `${workerOf(props.card)} · came back`
    const h = hoursOf(month(), p().id)
    return rowLine(props.card, h, clock(), now(), dailyOf(h, clock(), now()))
  }
  return (
    <ListRow
      testTag={`pick:${p().id}`}
      hue={hueOf(p().worker)}
      title={p().title}
      subtitle={line()}
      subtitleTone={props.card.going ? 'danger' : props.card.back ? 'warning' : 'muted'}
      selected={shownId() === p().id}
      trailing={
        <Text role="code" tone={silent() && silentCount(props.card).close ? 'warning' : 'muted'}>
          {silent() ? silentCount(props.card).text.replace(' of ', '/') : String(props.card.lately || p().count)}
        </Text>
      }
      onPress={() => setPicked(p().id)}
    />
  )
}

export { setPicked as pick }
