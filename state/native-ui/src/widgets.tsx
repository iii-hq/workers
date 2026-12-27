/**
 * The worker's widgets for the iii app's Home (board J2, without the map).
 * Home is seen by whoever holds the phone, so a value is shown only of a key
 * the person pinned; the live one names keys and functions, and the breakdown
 * counts the few values of a field the person chose for it.
 */

import {
  Button,
  Chart,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  defineWidget,
  For,
  iii,
  Match,
  Meter,
  on,
  onCleanup,
  param,
  Row,
  Show,
  Slider,
  Switch,
  Text,
  Timestamp,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import { Switch as Choose, mapArray } from 'solid-js'
import { type Pinned, PinValue, useFlag, usePin, useSeries } from './cards'
import { lastPin, loadDevice, pins, pinsReady } from './device'
import { Feed, type FeedRow, rateText } from './feed'
import { count } from './format'
import { commonest, type Hue, optionsOf } from './kinds'
import { useChannel } from './live'
import type { Pin } from './pins'
import { createScope } from './scope'

// `useWidget().box()` is the body's box, under the header the host draws.

const usePinned = (pin: Pin): Pinned =>
  usePin(
    useChannel(() => pin),
    () => pin,
  )

/** What to do to have something here. */
function Hint(props: { children: string }) {
  return (
    <Text testTag="hint" role="small" tone="secondary" maxLines={4}>
      {props.children}
    </Text>
  )
}

// ── A pinned key ────────────────────────────────────────────────────────────

export const pin = defineWidget({
  title: 'Pinned key',
  icon: 'pin',
  blurb: 'One of your pinned keys as it changes: a counter, a flag, a status',
  sizes: ['S', 'M'],
  size: 'S',
  params: {
    // Not its place in the list: that changes, and a switch on Home would then be another key's.
    pin: param.number({ label: 'Number of the pinned key', default: 1, min: 1, step: 1 }),
  },
  view: PinView,
})

function PinView() {
  void loadDevice()
  const w = useWidget<typeof pin>()
  const which = createMemo(() => pins().find((one) => one.n === w.params().pin) ?? null)
  const why = () => {
    const { pin: n } = w.params()
    if (n <= lastPin()) return `Key ${n} was removed from the pinned keys. Choose another one in the widget's settings.`
    return pins().length
      ? `No pinned key has the number ${n}. Edit the pinned keys in State to see theirs.`
      : 'Pin a key in State to see it here.'
  }
  return (
    <Widget
      testTag="pin-widget"
      title={which()?.scope}
      open={which() ? 'key' : 'root'}
      openParams={which() ? { scope: which()?.scope ?? '', key: which()?.key ?? '' } : undefined}
    >
      <Show
        when={which()}
        keyed
        fallback={
          <Show when={pinsReady()}>
            <Hint>{why()}</Hint>
          </Show>
        }
      >
        {(mine) => (
          <Column gap={4} weight={1}>
            <Text testTag="widget-key" role="title" maxLines={1} overflow="middle">
              {mine.key}
            </Text>
            <PinBody pin={mine} small={w.size() === 'S'} />
          </Column>
        )}
      </Show>
    </Widget>
  )
}

/** `small`: a switch's share in words only, no slider. */
function PinBody(props: { pin: Pin; small: boolean }) {
  const pinned = usePinned(props.pin)
  const line = useSeries(pinned)
  const figure = () => {
    const now = pinned.control()
    return now?.kind === 'number' ? now.text : null
  }
  return (
    <Choose fallback={<PinValue pin={props.pin} pinned={pinned} />}>
      <Match when={figure() !== null}>
        <Column weight={1} gap={2}>
          <Text testTag="figure" role="display" maxLines={1}>
            {figure()}
          </Text>
          <Text testTag="step" role="small" tone={line().delta?.startsWith('-') ? 'secondary' : 'success'}>
            {line().delta ?? ''}
          </Text>
          <Chart
            testTag="figure-series"
            visible={line().series.length > 1}
            kind="area"
            weight={1}
            series={line().series}
            min={line().floor}
          />
        </Column>
      </Match>
      <Match when={pinned.control()?.kind === 'switch'}>
        <Flag pin={props.pin} pinned={pinned} slider={!props.small} />
      </Match>
    </Choose>
  )
}

// ── Switches ────────────────────────────────────────────────────────────────

/** A pinned switch: its state in words, and the switch. It asks in its own place. */
function Flag(props: { pin: Pin; pinned: Pinned; name?: boolean; slider?: boolean }) {
  const flag = useFlag(props)
  const said = () => {
    const share = flag.percent()
    const now = !flag.control()?.on
      ? props.pin.ask || flag.reaction()
        ? 'Asks before turning on'
        : 'Off'
      : share === null
        ? 'On'
        : share === 100
          ? 'On for everyone'
          : `On for ${share}%`
    return [flag.shown(), now].filter((part) => part !== null).join(' · ')
  }
  return (
    <Column gap={8}>
      <Show
        when={!flag.asking()}
        fallback={
          <Row gap={8} align="center" wrap>
            <Column weight={props.name ? 1 : 0}>
              <Text role="strong" maxLines={1}>
                {props.name ? `Turn on ${flag.label()}?` : flag.question()}
              </Text>
              <Show when={flag.reaction()}>
                <Text testTag="flag-reaction" role="small" tone="secondary" maxLines={props.name ? 1 : 2}>
                  {flag.reaction()}
                </Text>
              </Show>
            </Column>
            <Button small kind="ghost" testTag="flag-cancel" onPress={flag.cancel}>
              Cancel
            </Button>
            <Button small kind="destructive" testTag="flag-confirm" onPress={flag.confirm}>
              Turn on
            </Button>
          </Row>
        }
      >
        <Row gap={12} align="center">
          <Column weight={1}>
            <Show when={props.name}>
              <Text role="strong" maxLines={1} overflow="middle">
                {props.pin.key}
              </Text>
            </Show>
            <Text testTag="flag-said" role="small" tone="secondary" maxLines={1}>
              {said()}
            </Text>
          </Column>
          <Switch
            testTag="flag"
            a11yLabel={flag.label()}
            checked={flag.control()?.on ?? false}
            enabled={flag.enabled()}
            onChange={flag.press}
          />
        </Row>
      </Show>
      <Show when={props.slider && flag.control()?.share}>
        {(share) => (
          <Slider
            testTag="flag-share"
            a11yLabel={`${share().path[0]} percent`}
            value={share().percent}
            min={0}
            max={100}
            step={Number.isInteger(share().percent) ? 1 : undefined}
            enabled={iii.env.online}
            onChange={flag.slide}
            onCommit={flag.slid}
          />
        )}
      </Show>
    </Column>
  )
}

export const flags = defineWidget({
  title: 'Switches',
  icon: 'toggle-left',
  blurb: 'Your pinned switches, to turn on and off from Home',
  sizes: ['M', 'L'],
  size: 'M',
  view: FlagsView,
})

/** Its name and its state in words, beside the switch. */
const FLAG_ROW = 56
/** A body measured in pixels comes back a fraction of a dp under the rows that fill it exactly. */
const SLACK = 1

function FlagsView() {
  void loadDevice()
  const w = useWidget<typeof flags>()
  const all = mapArray(pins, (mine) => ({ pin: mine, pinned: usePinned(mine) }))
  const switches = createMemo(() => all().filter((one) => one.pinned.control()?.kind === 'switch'))
  const reading = () => all().some((one) => one.pinned.value.held().status === 'loading')
  // Whole rows only: a widget never shows half of one. They share the body, with no gap.
  const fit = () => Math.floor((w.box().h + SLACK) / FLAG_ROW)
  const row = () => (fit() > 0 ? Math.min(FLAG_ROW, w.box().h / fit()) : FLAG_ROW)
  const left = () => switches().length - fit()
  return (
    <Widget testTag="flags-widget" badge={left() > 0 ? `${count(left())} more` : undefined} open="root">
      <Show
        when={switches().length}
        fallback={
          <Show when={pinsReady() && !reading()}>
            <Hint>Pin a flag in State, a yes or no, to turn it on and off here.</Hint>
          </Show>
        }
      >
        <Column>
          <For each={switches().slice(0, fit())}>
            {(one, i) => (
              <Column>
                <Show when={i() > 0}>
                  <Divider />
                </Show>
                <Column testTag="flag-row" height={row() - 1} justify="center">
                  <Flag pin={one.pin} pinned={one.pinned} name />
                </Column>
              </Column>
            )}
          </For>
        </Column>
      </Show>
    </Widget>
  )
}

// ── Live ────────────────────────────────────────────────────────────────────

const ONE_SCOPE = 'scope'

export const live = defineWidget({
  title: 'Live',
  icon: 'activity',
  blurb: 'How much is being written, and the last keys that changed',
  sizes: ['M', 'L'],
  size: 'M',
  params: {
    of: param.one(
      [
        { value: 'all', label: 'Every scope' },
        { value: ONE_SCOPE, label: 'One scope' },
      ],
      { label: 'Listen to', default: 'all' },
    ),
    scope: param.from('state::scope-options', { label: 'Scope', when: { of: ONE_SCOPE } }),
  },
  view: LiveView,
})

/** Two lines: the key, and who wrote it. */
const CHANGE_ROW = 48
/** The chart's height, and how far it gives way to a row. */
const CHART = 72
const LEAST_CHART = 40
const GAP = 8

function LiveView() {
  const w = useWidget<typeof live>()
  const only = createMemo(() => (w.params().of === ONE_SCOPE ? w.params().scope || null : null))
  const channel = useChannel(() => {
    if (w.params().of !== ONE_SCOPE) return {}
    const scope = only()
    return scope === null ? null : { scope }
  })
  const [feed, setFeed] = createSignal(new Feed(Date.now()))
  const [beat, setBeat] = createSignal(0)
  // Another scope, or none chosen yet: what was counted is not of it.
  const listening = createMemo(() => JSON.stringify([w.params().of, only()]))
  createEffect(on(listening, () => setFeed(new Feed(Date.now())), { defer: true }))
  createEffect(() => {
    if (!iii.env.visible || !iii.env.online) feed().stop(Date.now())
  })
  createEffect(
    on(
      channel.epoch,
      (heard) => {
        if (!heard) return
        feed().start(Date.now())
        setBeat((n) => n + 1)
      },
      { defer: true },
    ),
  )
  // At most one picture a second, and one a second while the rate moves, down to none.
  let heard = false
  let counted = false
  const clock = setInterval(() => {
    const some = feed().rate(Date.now()).writes > 0
    if (!heard && !some && !counted) return
    heard = false
    counted = some
    setBeat((n) => n + 1)
  }, 1000)
  onCleanup(() => clearInterval(clock))
  onCleanup(
    channel.listen((event) => {
      feed().add(event, Date.now())
      heard = true
    }),
  )
  const now = createMemo(() => {
    beat()
    return feed().minute()
  })
  const rate = createMemo(() => {
    beat()
    const { value, unit } = rateText(feed().rate(Date.now()))
    return `${value} ${unit}`
  })
  // Whole rows only: as many as fit under the chart, and the chart gives way
  // for the first one when none does.
  const rows = createMemo(() => {
    beat()
    const under = (chart: number) => Math.max(0, Math.floor((w.box().h - chart - GAP) / CHANGE_ROW))
    return feed()
      .list()
      .slice(0, under(CHART) || Math.min(1, under(LEAST_CHART)))
  })
  const chart = () => Math.max(0, Math.min(CHART, w.box().h - (rows().length ? GAP : 0) - rows().length * CHANGE_ROW))
  const bars = () => {
    const at = now()
    return at ? at.updated.map((n, i) => n + at.created[i] + at.deleted[i]) : []
  }
  const unset = () => w.params().of === ONE_SCOPE && only() === null
  return (
    <Widget
      testTag="live-widget"
      title={only() ?? undefined}
      badge={now() ? rate() : undefined}
      open="live"
      openParams={only() === null ? undefined : { scope: only() }}
    >
      <Show
        when={now()}
        fallback={
          <Hint>{unset() ? "Choose the scope in the widget's settings." : 'Waiting for the first write.'}</Hint>
        }
      >
        {(minute) => (
          <Column gap={GAP} weight={1}>
            <Chart
              testTag="live-bars"
              kind="bar"
              height={chart()}
              series={[bars()]}
              tones={['muted']}
              live={{ at: minute().at, every: 1000 }}
              a11yLabel="Writes by second, the last minute"
            />
            <Column visible={rows().length > 0}>
              <For each={rows()}>
                {(row) => (
                  <Column height={CHANGE_ROW} justify="center">
                    <Row gap={8} align="center">
                      <Text testTag="changed" role="strong" weight={1} maxLines={1} overflow="middle">
                        {`${row.scope} / ${row.key}`}
                      </Text>
                      <Timestamp at={row.at} style="short" role="small" tone="muted" />
                    </Row>
                    <Text role="small" tone="secondary" maxLines={1} overflow="middle">
                      {written(row)}
                    </Text>
                  </Column>
                )}
              </For>
            </Column>
          </Column>
        )}
      </Show>
    </Widget>
  )
}

/** Never the value: the person did not pin this key. */
const SAID = { created: 'Created', updated: 'Written', deleted: 'Deleted' }
const written = (row: FeedRow) => `${SAID[row.type]}${row.writer ? ` by ${row.writer}` : ''}`

// ── Breakdown ───────────────────────────────────────────────────────────────

export const breakdown = defineWidget({
  title: 'Breakdown',
  icon: 'list-filter',
  blurb: 'A scope by one of its fields: how many orders are paid, shipped, pending',
  sizes: ['M', 'L'],
  size: 'L',
  params: {
    scope: param.from('state::scope-options', { label: 'Scope' }),
    field: param.text({ label: 'Field', default: '', maxChars: 100, placeholder: 'status' }),
  },
  view: BreakdownView,
})

/** At least, and the rows share what is left of the height. */
const PART_ROW = 36
const TOTAL = 56

function BreakdownView() {
  const w = useWidget<typeof breakdown>()
  const [head, setHead] = createSignal<Head | null>(null)
  const scope = createMemo(() => w.params().scope)
  const field = () => w.params().field.trim()
  return (
    <Widget
      testTag="breakdown-widget"
      title={scope() ? (field() ? head()?.title : scope()) : undefined}
      badge={scope() && field() ? head()?.badge : undefined}
      open={scope() ? 'scope' : 'root'}
      openParams={scope() ? { scope: scope() } : undefined}
    >
      <Show when={scope()} keyed fallback={<Hint>Choose a scope in the widget's settings.</Hint>}>
        {(name) => (
          // Never a field of the app's choosing: Home would show what it holds, and that may be a secret.
          <Show when={field()} fallback={<Hint>Choose the field to count by in the widget's settings.</Hint>}>
            <Parts scope={name} field={field()} height={w.box().h} say={setHead} />
          </Show>
        )}
      </Show>
    </Widget>
  )
}

interface Part {
  label: string
  hue: Hue
  value: number
}

interface Head {
  title: string
  badge?: string
}

function Parts(props: { scope: string; field: string; height: number; say: (head: Head) => void }) {
  const channel = useChannel(() => ({ scope: props.scope }))
  const data = createScope(channel, props.scope)
  createEffect(() => {
    if (data.loaded()) data.all()
  })
  const parts = createMemo((): Part[] | null => {
    const facts = data.neighbours().get([props.field])
    // Counted whatever it holds, also a value seen once; prose is not a value to count.
    if (facts?.textCount && !facts.prose) {
      return optionsOf(commonest(facts)).map(({ value, hue }) => ({
        label: value,
        hue,
        value: facts.texts.get(value) ?? 0,
      }))
    }
    const { yes = 0, no = 0 } = facts?.toggles ?? {}
    if (!facts || yes + no === 0 || yes + no + facts.nulls !== facts.seen) return null
    return [
      { label: 'yes', hue: 'blue', value: yes },
      { label: 'no', hue: 'purple', value: no },
    ]
  })
  const fit = () => Math.max(1, Math.floor((props.height - TOTAL) / PART_ROW))
  createEffect(() => {
    const left = (parts()?.length ?? 0) - fit()
    props.say({
      title: parts() ? `${props.scope}, by ${props.field}` : props.scope,
      badge: left > 0 ? `${count(left)} more` : undefined,
    })
  })
  /** What the big number counts, by the scope's name: every key, or the ones read; and the ones the bars leave out. */
  const of = () => {
    const read = data.entries().length
    const without = read - (parts() ?? []).reduce((sum, part) => sum + part.value, 0)
    const what = data.complete() ? props.scope : `of ${count(data.total())} ${props.scope}`
    return without ? `${what}, ${count(without)} without ${props.field}` : what
  }
  const most = () => Math.max(1, ...(parts() ?? []).map((part) => part.value))
  const why = () => {
    if (data.error() && !data.loaded()) return `It could not be read. ${data.error()}`
    if (!data.loaded()) return ''
    if (!data.entries().length) return 'It has no keys.'
    return `${props.field} holds no texts to count here.`
  }
  return (
    <Show when={data.loaded() && parts()} fallback={<Hint>{why()}</Hint>}>
      {(list) => (
        <Column weight={1}>
          <Row gap={8} align="end" height={TOTAL}>
            <Text testTag="total" role="display" maxLines={1}>
              {count(data.entries().length)}
            </Text>
            <Text testTag="of" tone="secondary" weight={1} maxLines={1} overflow="middle">
              {of()}
            </Text>
          </Row>
          <For each={list().slice(0, fit())}>
            {(part, i) => (
              <Column weight={1}>
                <Show when={i() > 0}>
                  <Divider />
                </Show>
                <Row weight={1} gap={12} align="center">
                  <Text testTag="part" weight={2} maxLines={1}>
                    {part.label}
                  </Text>
                  <Column weight={3}>
                    <Meter values={[part.value]} max={most()} hues={[part.hue]} thickness={12} a11yLabel={part.label} />
                  </Column>
                  <Text testTag="part-count" width={56} align="end">
                    {count(part.value)}
                  </Text>
                </Row>
              </Column>
            )}
          </For>
        </Column>
      )}
    </Show>
  )
}

export const widgets = { pin, flags, live, breakdown }
