/**
 * What they did (D15): each act with the screen before and after it. A bar
 * per act, in order; play goes through them.
 */
import {
  Button,
  Chart,
  Chip,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  EmptyState,
  For,
  type Hue,
  IconButton,
  Image,
  iii,
  type JsonObject,
  List,
  ListRow,
  onCleanup,
  type Padding,
  Page,
  Row,
  Scroll,
  Segmented,
  Show,
  Text,
  Timestamp,
  type Tone,
  useContext,
} from '@iii-dev/native-ui'
import { openChat, share } from '../actions'
import { strip, timesNowhere } from '../model/acts'
import { type Act, fileOf, type Picture } from '../model/api'
import { actions, actTitle, many, ordinal, outcome, wentNowhere } from '../model/words'
import { acts, keeps, machineOf, more, nameOf, none, OnScreen, sessions, usePast } from '../store'
import { pointOf, regionOf, Waiting } from '../ui'
import { KeepNote } from './keep'

/** The bars there is room for on a phone. */
const BARS = 56
const STEP_MS = 1100

interface Item {
  [key: string]: unknown
  key: string
  at: number
  hue: Hue
  title: string
  detail: string
  selected: boolean
}

/** What is looked at: an act of a list, before or after it, and going through them by itself. */
export function useShown(list: () => readonly Act[], first?: string) {
  const [picked, setPicked] = createSignal<string | null>(first ?? null)
  const [after, setAfter] = createSignal(true)
  const [playing, setPlaying] = createSignal(false)
  const place = useContext(OnScreen)
  const act = createMemo(() => list().find((a) => a.id === picked()) ?? list()[0])
  const pick = (id: string | null) => {
    setPlaying(false)
    setPicked(id)
    setAfter(true)
  }
  /** `by` acts later (or earlier); false at the end. */
  const step = (by: number): boolean => {
    const all = list()
    const next = all[all.findIndex((a) => a.id === act()?.id) - by]
    if (!next) return false
    setPicked(next.id)
    return true
  }
  createEffect(() => {
    if (!playing()) return
    if (!place() || !iii.env.visible) return void setPlaying(false)
    // The screen before, then what came of it, then the next.
    const timer = setInterval(() => {
      if (!after()) setAfter(true)
      else if (step(1)) setAfter(false)
      else setPlaying(false)
    }, STEP_MS)
    onCleanup(() => clearInterval(timer))
  })
  return {
    act,
    after,
    setAfter: (on: boolean) => {
      setPlaying(false)
      setAfter(on)
    },
    pick,
    step: (by: number) => {
      setPlaying(false)
      setAfter(true)
      return step(by)
    },
    playing,
    play: () => {
      if (playing()) return void setPlaying(false)
      const all = list()
      // At the newest there is nothing left to go through: from the oldest again.
      if (act()?.id === all[0]?.id) setPicked(all[all.length - 1]?.id ?? null)
      setAfter(false)
      setPlaying(true)
    },
    picture: (): Picture | null => {
      const a = act()
      return a ? (after() ? a.after : a.before) : null
    },
  }
}
export type Showing = ReturnType<typeof useShown>

/** The picture of what is looked at, around the place it was done. */
export function ShownPicture(props: { shown: Showing; height?: number; weight?: number; whole?: boolean }) {
  const act = () => props.shown.act()
  return (
    <Show when={act()?.computer} keyed>
      {(_: string) => (
        <Show
          when={props.shown.picture()}
          fallback={
            <Column
              height={props.height}
              weight={props.weight}
              width={-1}
              align="center"
              justify="center"
              padding={24}
              testTag="no-picture"
            >
              <Text tone="muted" align="center">
                {act()?.settled
                  ? `No picture of the screen ${props.shown.after() ? 'after' : 'before'} this.`
                  : 'The screen is still moving.'}
              </Text>
            </Column>
          }
        >
          {(p: () => Picture) => (
            <Image
              testTag="picture"
              a11yLabel={`The screen of ${nameOf(act())} ${props.shown.after() ? 'after' : 'before'} it`}
              file={fileOf(p(), keeps().pictureDays > 0)}
              aspect={p().width && p().height ? p().width / p().height : 1.6}
              width={-1}
              height={props.height}
              weight={props.weight}
              zoom
              region={props.whole ? null : regionOf(act())}
              point={pointOf(act())}
            />
          )}
        </Show>
      )}
    </Show>
  )
}

/** One bar per act, the oldest first; amber where nothing changed. */
export function Bars(props: {
  acts: readonly Act[]
  picked?: string
  places?: number
  height?: number
  onPick: (act: Act) => void
}) {
  const bars = createMemo(() => strip(props.acts, props.places ?? BARS))
  const tones = (): (Tone | null)[] =>
    bars().map((a) => (a ? (wentNowhere(a) ? 'warning' : a.ok ? 'secondary' : 'danger') : null))
  return (
    <Chart
      testTag="bars"
      a11yLabel={`${many(props.acts.length, 'action')}, the newest last`}
      kind="bar"
      width={-1}
      height={props.height ?? 44}
      min={0}
      max={1}
      series={bars().map((a) => (a ? 1 : null))}
      labels={bars().map((a) => (a ? actTitle(a, machineOf(a.computer)) : ''))}
      tones={tones()}
      selected={props.picked ? bars().findIndex((a) => a?.id === props.picked) : null}
      onSelect={(i) => {
        const act = bars()[i]
        if (act) props.onPick(act)
      }}
    />
  )
}

export function DidPage(props: { params: JsonObject }) {
  const asked = typeof props.params.computer === 'string' ? props.params.computer : null
  const first = typeof props.params.act === 'string' ? props.params.act : undefined
  const [picked, setPicked] = createSignal(asked ?? acts().find((a) => a.id === first)?.computer ?? null)
  const [nothing, setNothing] = createSignal(false)

  /** The computers something was done on, the last one used first. */
  const tabs = createMemo(() => {
    const counts = new Map<string, number>()
    for (const a of acts()) counts.set(a.computer, (counts.get(a.computer) ?? 0) + 1)
    const open = picked()
    if (open && !counts.has(open) && machineOf(open)) counts.set(open, 0)
    return [...counts].map(([computer, count]) => ({ computer, count }))
  })
  const computer = () => picked() ?? tabs()[0]?.computer ?? ''
  const past = usePast(() => ({ computer: computer() }))
  const all = past.acts
  /** The list has a part of them. */
  const cut = () => past.older() || past.newer()
  const count = (t: { computer: string; count: number }) =>
    t.computer === computer() ? `${all().length}${cut() ? '+' : ''}` : `${t.count}${more() ? '+' : ''}`
  const wrong = createMemo(() => all().filter(wentNowhere))
  const listed = createMemo(() => (nothing() ? wrong() : all()))
  const shown = useShown(listed, first)

  const rows = createList<Item>({ key: 'key' })
  createEffect(() => {
    const on = shown.act()?.id
    rows.set(
      listed().map((a) => ({
        key: a.id,
        at: a.at,
        hue: wentNowhere(a) ? 'amber' : 'none',
        title: actTitle(a, machineOf(a.computer)),
        detail: outcome(a),
        selected: a.id === on,
      })),
    )
  })
  const switchTo = (to: string) => {
    setPicked(to)
    setNothing(false)
    shown.pick(null)
  }
  const height = () => Math.round(Math.min(360, Math.max(180, iii.env.height * 0.3)))
  return (
    <Page
      title="What they did"
      subtitle={actions(acts().length, more())}
      actions={
        <IconButton
          testTag="share"
          icon="share-2"
          label="Share this picture"
          enabled={!!shown.picture()}
          onPress={() => void share(shown.picture(), nameOf(shown.act()))}
        />
      }
    >
      <Show when={sessions()} fallback={<Waiting />}>
        <Show when={keeps().enabled && acts().length} fallback={<Nothing />}>
          <Column weight={1}>
            <Show when={tabs().length > 1}>
              <Scroll axis="horizontal">
                <Row gap={8} padding={[12, 16]}>
                  <For each={tabs()}>
                    {(t) => (
                      <Chip
                        testTag={`on-${t.computer}`}
                        selected={t.computer === computer()}
                        onPress={() => switchTo(t.computer)}
                      >
                        {`${nameOf(t)} ${count(t)}`}
                      </Chip>
                    )}
                  </For>
                </Row>
              </Scroll>
            </Show>
            <Show
              when={shown.act()}
              fallback={
                <Text tone="muted" padding={24} testTag="none">
                  {none()}
                </Text>
              }
            >
              <ShownPicture shown={shown} height={height()} />
              <Caption shown={shown} acts={all()} />
              <Row gap={12} padding={[0, 16, 12, 16]} align="center">
                <IconButton
                  testTag="play"
                  icon={shown.playing() ? 'pause' : 'play'}
                  label={shown.playing() ? 'Stop' : 'Go through them'}
                  onPress={() => shown.play()}
                />
                <Column weight={1}>
                  <Bars acts={listed()} picked={shown.act()?.id} onPick={(a) => shown.pick(a.id)} />
                </Column>
              </Row>
              <Asked act={shown.act()} />
              <Row gap={8} padding={[0, 16, 8, 16]} align="center" visible={wrong().length > 0}>
                <Chip testTag="all" selected={!nothing()} onPress={() => setNothing(false)}>
                  Everything
                </Chip>
                <Chip testTag="nothing" selected={nothing()} onPress={() => setNothing(true)}>
                  {`Changed nothing ${wrong().length}${cut() ? '+' : ''}`}
                </Chip>
              </Row>
            </Show>
            <List
              testTag="rows"
              weight={1}
              source={rows}
              dividers
              templates={[
                (row) => (
                  <ListRow
                    time={row.at}
                    hue={row.hue}
                    title={row.title}
                    subtitle={row.detail}
                    selected={row.selected}
                    onPress={(item: Item) => shown.pick(item.key)}
                  />
                ),
              ]}
              onEndReached={() => void past.loadOlder()}
              header={
                <Row padding={[0, 8]} visible={past.newer()}>
                  <Button testTag="newer" kind="ghost" small onPress={() => void past.loadNewer()}>
                    Show newer ones
                  </Button>
                </Row>
              }
              footer={<KeepNote />}
            />
          </Column>
        </Show>
      </Show>
    </Page>
  )
}

/** What it was, when, what came of it; the screen before or after. */
export function Caption(props: { shown: Showing; acts: readonly Act[]; padding?: number }) {
  const act = () => props.shown.act() as Act
  const times = () => timesNowhere(props.acts, act(), machineOf(act().computer))
  const said = () => {
    const text = outcome(act())
    return `, ${text[0].toLowerCase()}${text.slice(1)}${times() > 1 ? `, ${ordinal(times())} time` : ''}`
  }
  const tone = (): Tone => (wentNowhere(act()) ? 'attention' : 'muted')
  return (
    <Row gap={12} padding={[12, props.padding ?? 16]} align="center">
      <Column weight={1} gap={2}>
        <Text role="strong" maxLines={2} testTag="title">
          {actTitle(act(), machineOf(act().computer))}
        </Text>
        <Row align="center">
          <Timestamp at={act().at} style="time" role="small" tone={tone()} />
          <Text role="small" tone={tone()} maxLines={1} weight={1} testTag="said">
            {said()}
          </Text>
        </Row>
      </Column>
      <Segmented
        testTag="side"
        options={['Before', 'After']}
        selected={props.shown.after() ? 1 : 0}
        onSelect={(i) => props.shown.setAfter(i === 1)}
      />
    </Row>
  )
}

/** Whose doing it was: the chat it was asked in, one press away. */
export const Asked = (props: { act: Act | undefined; padding?: Padding }) => (
  <Show when={props.act?.conversation?.id} keyed>
    {(_: string) => (
      <Row padding={props.padding ?? [0, 8, 8, 8]}>
        <Button
          testTag="chat"
          kind="ghost"
          small
          icon="message-circle"
          onPress={() => void (props.act && openChat(props.act))}
        >
          {props.act?.conversation?.name
            ? `Asked in “${props.act.conversation.name}”`
            : 'Open the chat it was asked in'}
        </Button>
      </Row>
    )}
  </Show>
)

/** Nothing on the list: nobody did anything, or nothing is remembered. */
export function Nothing() {
  return (
    <Column weight={1}>
      <EmptyState
        testTag="empty"
        icon="history"
        title={keeps().enabled ? 'Nothing on the list from the last day' : 'What they do is not remembered'}
        description={
          keeps().enabled
            ? 'What is clicked and typed on your computers shows up here, with the screen before and after.'
            : 'Somebody turned it off. Turn it on to see what is clicked and typed from now on.'
        }
      />
      <KeepNote />
    </Column>
  )
}
