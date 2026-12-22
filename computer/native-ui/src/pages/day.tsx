/**
 * What they did, wide (D19): a lane per computer with every piece of work on
 * it, the picture of one act, and the acts of that piece beside it. A day
 * here is the 24 hours that end now, or the 24 before them.
 */
import {
  Button,
  Column,
  createEffect,
  createMemo,
  createSignal,
  For,
  IconButton,
  iii,
  type JsonObject,
  onCleanup,
  Page,
  Row,
  Scroll,
  Segmented,
  Show,
  Spinner,
  Text,
  Timeline,
  type TimelineHighlight,
  type TimelineTrack,
  Timestamp,
  type Tone,
  untrack,
} from '@iii-dev/native-ui'
import { share } from '../actions'
import { PAUSE, type Stretch, stretches, timesNowhere } from '../model/acts'
import { type Act, why } from '../model/api'
import { actions, actTitle, DAY, MINUTE, ordinal, outcome, wentNowhere } from '../model/words'
import { acts, keeps, loadOlder, machineOf, more, nameOf, now, readDay, sessions } from '../store'
import { ActRow, isRoomy, SIDE, Waiting } from '../ui'
import { Asked, Nothing, ShownPicture, useShown } from './did'
import { KeepNote } from './keep'

const LABELS = 140
/** Every lane and the hours over them; more lanes than these scroll. */
const LANE = 57
const LANES = 4
/** Rows of a long piece at a time: those around the act that is looked at. */
const ROWS = 24

export function DayPage(props: { params: JsonObject }) {
  const asked = typeof props.params.act === 'string' ? props.params.act : null
  const on = typeof props.params.computer === 'string' ? props.params.computer : null
  /** How many days back; 0 follows what is done now. */
  const [back, setBack] = createSignal(0)
  const [day, setDay] = createSignal<{ acts: Act[]; more: boolean } | null>(null)
  const [failed, setFailed] = createSignal('')
  const [end, setEnd] = createSignal(untrack(now))
  createEffect(() => {
    const days = back()
    setDay(null)
    setFailed('')
    if (!days) return
    const to = untrack(now) - days * DAY
    setEnd(to)
    let gone = false
    onCleanup(() => {
      gone = true
    })
    readDay(to - DAY, to).then(
      (journal) => gone || setDay({ acts: journal.acts, more: journal.more }),
      (e) => gone || setFailed(why(e)),
    )
  })
  const list = () => (back() ? (day()?.acts ?? []) : acts())
  const works = createMemo(() => stretches(list()))

  const [picked, setPicked] = createSignal<string | null>(null)
  /** The piece of work that is looked at: by the act that was asked for, or the newest. */
  const work = createMemo((): Stretch | undefined => {
    const all = works()
    const id = picked()
    return (
      all.find((w) => (id ? w.acts.some((a) => a.id === id) : asked !== null && w.acts.some((a) => a.id === asked))) ??
      all.find((w) => !id && w.computer === on) ??
      all[0]
    )
  })
  const shown = useShown(() => work()?.acts ?? [], asked ?? undefined)
  const pick = (w: Stretch | undefined, act?: Act) => {
    if (!w) return
    // Its first act is its name for good: more may come after the newest.
    setPicked((act ?? w.acts[w.acts.length - 1]).id)
    shown.pick((act ?? w.acts[0]).id)
  }

  const from = () => {
    const first = list()[list().length - 1]?.at ?? now()
    return Math.min(first, to() - 30 * MINUTE)
  }
  const to = () => (back() ? (list()[0]?.at ?? end()) + 5 * MINUTE : now())
  const tracks = createMemo((): TimelineTrack[] => {
    const lanes = new Map<string, Stretch[]>()
    for (const w of works()) lanes.set(w.computer, [...(lanes.get(w.computer) ?? []), w])
    return [...lanes].map(([computer, all]) => {
      const stuck = all.filter((w) => w.stuck).length
      return {
        id: computer,
        label: nameOf({ computer }),
        ...(stuck
          ? { detail: stuck === 1 ? 'Got stuck' : `Got stuck ${stuck} times`, detailTone: 'attention' as const }
          : {}),
        marks: all.map((w) => ({ at: w.from, for: Math.max(MINUTE, w.to - w.from), id: w.id })),
      }
    })
  })
  const highlights = (): TimelineHighlight[] => {
    const w = work()
    return w
      ? [{ at: w.from, for: Math.max(MINUTE, w.to - w.from), tone: w.stuck ? 'attention' : 'accent', label: 'Shown' }]
      : []
  }
  return (
    <Page
      title="What they did"
      subtitle={back() ? (back() === 1 ? 'The day before' : `${back()} days back`) : 'The last 24 hours'}
      actions={
        <>
          <IconButton
            testTag="earlier"
            icon="chevron-left"
            label="The day before"
            enabled={keeps().enabled && back() + 1 < Math.max(1, keeps().days)}
            onPress={() => {
              setPicked(null)
              setBack(back() + 1)
            }}
          />
          <IconButton
            testTag="later"
            icon="chevron-right"
            label="The day after"
            enabled={back() > 0}
            onPress={() => {
              setPicked(null)
              setBack(back() - 1)
            }}
          />
          <Button
            testTag="share"
            kind="ghost"
            icon="share-2"
            enabled={!!shown.picture()}
            onPress={() => void share(shown.picture(), nameOf(shown.act()))}
          >
            Share this picture
          </Button>
        </>
      }
    >
      <Show when={sessions()} fallback={<Waiting />}>
        <Show
          when={!failed()}
          fallback={
            <Text tone="danger" padding={24} testTag="failure">
              {failed()}
            </Text>
          }
        >
          <Show when={!back() || day()} fallback={<Spinner testTag="loading" padding={32} />}>
            <Show
              when={keeps().enabled && work()}
              fallback={
                <Show when={back() && keeps().enabled} fallback={<Nothing />}>
                  <Row gap={4} padding={24} justify="center" testTag="empty-day">
                    <Text tone="muted">Nothing on the list from the 24 hours before</Text>
                    <Timestamp at={end()} style="dateTime" tone="muted" />
                  </Row>
                </Show>
              }
            >
              {(w) => (
                <Column weight={1}>
                  <Column padding={[12, 24, 0, 24]}>
                    <Timeline
                      testTag="day"
                      a11yLabel="When something was done on each computer"
                      width={-1}
                      height={24 + LANE * Math.min(LANES, Math.max(1, tracks().length))}
                      labelWidth={LABELS}
                      from={from()}
                      to={to()}
                      now={!back()}
                      tracks={tracks()}
                      highlights={highlights()}
                      onSelect={(id: string, mark: string | null) =>
                        pick(works().find((one) => one.id === mark) ?? works().find((one) => one.computer === id))
                      }
                    />
                  </Column>
                  <Row weight={1} align="stretch">
                    <Looked shown={shown} acts={w().acts} />
                    <Scroll width={isRoomy() ? 480 : 340}>
                      <Work
                        of={w()}
                        on={shown.act()?.id}
                        onPick={(act) => shown.pick(act.id)}
                        partial={!back() && more()}
                        cut={!!day()?.more}
                        more={
                          (back() ? !!day()?.more : more()) && w().from - (list()[list().length - 1]?.at ?? 0) <= PAUSE
                        }
                      />
                    </Scroll>
                  </Row>
                </Column>
              )}
            </Show>
          </Show>
        </Show>
      </Show>
    </Page>
  )
}

/** The act that is looked at: its picture, whole, before and after. */
function Looked(props: { shown: ReturnType<typeof useShown>; acts: readonly Act[] }) {
  const act = () => props.shown.act()
  const at = () => props.acts.findIndex((a) => a.id === act()?.id)
  const times = () => {
    const a = act()
    return a ? timesNowhere(props.acts, a, machineOf(a.computer)) : 1
  }
  const said = () => {
    const a = act()
    const text = a ? outcome(a) : ''
    return `, ${text.slice(0, 1).toLowerCase()}${text.slice(1)}${times() > 1 ? `, ${ordinal(times())} time` : ''}`
  }
  const tone = (): Tone => {
    const a = act()
    return a && wentNowhere(a) ? 'attention' : 'muted'
  }
  return (
    <Column weight={1} gap={12} padding={[16, 16, 16, 24]}>
      <Show when={act()}>
        {(a) => (
          <Row gap={8} align="center">
            <Column weight={1} gap={2}>
              <Text role="heading" maxLines={1} testTag="title">
                {actTitle(a(), machineOf(a().computer))}
              </Text>
              <Row align="center">
                <Timestamp at={a().at} style="time" role="small" tone={tone()} />
                <Text role="small" tone={tone()} maxLines={1} weight={1} testTag="said">
                  {said()}
                </Text>
              </Row>
            </Column>
            <IconButton
              testTag="previous"
              icon="chevron-left"
              label="The one before"
              enabled={at() < props.acts.length - 1}
              onPress={() => props.shown.step(-1)}
            />
            <IconButton
              testTag="next"
              icon="chevron-right"
              label="The next one"
              enabled={at() > 0}
              onPress={() => props.shown.step(1)}
            />
            <Segmented
              testTag="side"
              options={['Before', 'After']}
              selected={props.shown.after() ? 1 : 0}
              onSelect={(i) => props.shown.setAfter(i === 1)}
            />
          </Row>
        )}
      </Show>
      <ShownPicture shown={props.shown} weight={1} whole />
    </Column>
  )
}

/** One piece of work: whose it was, from when to when, and each thing done in it, the first one first. */
function Work(props: {
  of: Stretch
  on: string | undefined
  onPick: (act: Act) => void
  partial: boolean
  cut: boolean
  /** It may have begun before what was read. */
  more: boolean
}) {
  const title = () => {
    const w = props.of
    if (w.run) return `A task${w.acts[0].app ? ` in ${w.acts[0].app}` : ''}`
    return w.conversation?.name ?? nameOf(w)
  }
  /** Oldest first, as the rows are. */
  const inOrder = createMemo(() => [...props.of.acts].reverse())
  const first = createMemo(() => {
    const at = inOrder().findIndex((a) => a.id === props.on)
    return Math.floor(Math.max(0, at) / ROWS) * ROWS
  })
  const rows = createMemo(() => inOrder().slice(first(), first() + ROWS))
  return (
    <Column gap={12} padding={[16, 0, 24, 0]}>
      <Column gap={2} padding={[0, SIDE]}>
        <Text role="title" maxLines={2} testTag="work">
          {title()}
        </Text>
        <Row gap={4}>
          <Text tone="muted" maxLines={1}>{`${nameOf(props.of)}, `}</Text>
          <Timestamp at={props.of.from} style="time" tone="muted" />
          <Text tone="muted">to</Text>
          <Timestamp at={props.of.to} style="time" tone="muted" />
          <Text tone="muted" maxLines={1}>{`, ${actions(props.of.acts.length, props.more)}`}</Text>
        </Row>
      </Column>
      <Asked act={props.of.acts[0]} padding={[0, 8]} />
      <Text
        role="small"
        tone="muted"
        padding={[0, SIDE]}
        visible={props.of.acts.length > ROWS}
        testTag="which"
      >{`${first() + 1} to ${first() + rows().length} of ${props.of.acts.length}. The arrows go through all of them.`}</Text>
      <Column>
        <For each={rows()}>
          {(act) => (
            <ActRow
              group={{ act, count: 1 }}
              pictured
              selected={act.id === props.on}
              onPress={() => props.onPick(act)}
            />
          )}
        </For>
      </Column>
      <Row padding={[0, 8]} visible={props.partial}>
        <Button testTag="older" kind="ghost" small enabled={iii.env.online} onPress={() => void loadOlder()}>
          Show what was done before
        </Button>
      </Row>
      <Text role="small" tone="muted" padding={[0, SIDE]} visible={props.cut} testTag="cut">
        More was done that day than fits here: only its last 500 are shown.
      </Text>
      <KeepNote />
    </Column>
  )
}
