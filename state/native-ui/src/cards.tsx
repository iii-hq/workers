/** A pinned key as the control its value asks for: the board's cards, and what the widgets show. */

import {
  Button,
  Card,
  Chart,
  Column,
  createEffect,
  createMemo,
  createSignal,
  For,
  iii,
  Match,
  on,
  Row,
  Show,
  Slider,
  Spacer,
  StatusDot,
  Switch,
  Text,
  Timestamp,
  ValueView,
  withValueAt,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import { revive } from './editor'
import { type Json, type Path, same } from './json'
import { hintsFor, Neighbours } from './kinds'
import type { Channel } from './live'
import { type Control, controlOf, FLAG_NAMES, type Pin, Series } from './pins'
import { namesOf } from './save'
import { type KeyValue, type Saved, save, useKey } from './values'
import { reaction, useWatchers } from './watchers'

const nobody = new Neighbours()

/** A figure's recent values and its last step, as far as it was seen. */
export function useSeries(pinned: Pinned) {
  const [line, setLine] = createSignal<{ series: number[]; delta: string | null; floor: number | null }>({
    series: [],
    delta: null,
    floor: null,
  })
  let series: Series | undefined
  createEffect(
    on(pinned.control, (now) => {
      if (now?.kind !== 'number') return
      if (!series) series = new Series(now.value)
      else series.push(now.value)
      setLine({ series: series.line ?? [], delta: series.delta, floor: series.floor })
    }),
  )
  return line
}

/** Why a change made with a control did not land as asked; null when it did. */
function problem(saved: Saved, key: string): string | null {
  switch (saved.kind) {
    case 'saved':
      return saved.also.length ? `${key} was changed, but the store changed ${namesOf(saved.also)} too.` : null
    case 'nothing':
      return null
    case 'overwrote':
      return `${key} was saved over a change made at the same moment.`
    case 'conflict':
      return `${key} was not changed: somebody else just changed it.`
    case 'gone':
      return `${key} was not changed: it is no longer there.`
    case 'revived':
      return same(saved.value, saved.expected)
        ? `${key} was deleted while you changed it, and is there again.`
        : `${key} was deleted while you changed it, and holds only what you changed. Open it to write it whole or to remove it.`
    case 'partly':
      return `${key}: ${saved.line}`
    case 'refused':
      return `${key} was not changed. ${saved.why}`
    case 'failed':
      return `Nothing is known to be saved in ${key}. ${saved.why}`
  }
}

/** A pinned value, the control it asks for, and writing with it. */
export function usePin(channel: Channel, pin: () => Pin | null) {
  const value = useKey(channel, pin)
  const control = createMemo((): Control | null => {
    const held = value.held()
    return held.status === 'ready' ? controlOf(held.value, pin()?.key ?? '') : null
  })
  return {
    epoch: channel.epoch,
    value,
    control,
    json(): Json | undefined {
      const held = value.held()
      return held.status === 'ready' ? held.value : undefined
    },
    /** Writes one place of it: on screen at once, read again when it did not land. */
    async write(path: Path, next: Json): Promise<void> {
      const at = pin()
      const held = value.held()
      if (!at || held.status !== 'ready') return
      const mine = withValueAt(held.value, path, next)
      value.show(mine)
      const saved = await save(at.scope, at.key, held.value, mine)
      if (saved.kind === 'revived' && !same(saved.value, saved.expected)) {
        revive(at.scope, at.key, saved.value, saved.expected)
      }
      const why = problem(saved, at.key)
      if (!why) return
      iii.ui.toast(why, 'error')
      value.reload()
    },
  }
}
export type Pinned = ReturnType<typeof usePin>

/** Why there is no value to show. */
export function quiet(value: KeyValue): string {
  const held = value.held()
  switch (held.status) {
    case 'gone':
      return 'It is no longer there'
    case 'large':
      return 'Too large to show here'
    case 'failed':
      return held.why
    default:
      return 'Reading…'
  }
}

/** Whose card it is, as everywhere (board S1): the scope muted, the key under it. */
export function PinName(props: { pin: Pin }) {
  return (
    <Column>
      <Text role="small" tone="muted" maxLines={1}>
        {props.pin.scope || '(no name)'}
      </Text>
      <Text testTag="pin-key" role="strong" maxLines={1} overflow="middle">
        {props.pin.key || '(no name)'}
      </Text>
    </Column>
  )
}

/** A figure, with what it did since the app began to watch. */
export function PinNumber(props: { pin: Pin; pinned: Pinned; open?: () => void }) {
  const line = useSeries(props.pinned)
  const text = () => {
    const now = props.pinned.control()
    return now?.kind === 'number' ? now.text : ''
  }
  return (
    <Card testTag="pin-number" weight={1} gap={6} onPress={props.open}>
      <PinName pin={props.pin} />
      <Row align="end" gap={8}>
        <Text testTag="pin-figure" role="display" maxLines={1}>
          {text()}
        </Text>
        <Text
          testTag="pin-delta"
          role="small"
          tone={line().delta?.startsWith('+') ? 'success' : 'secondary'}
          visible={line().delta !== null}
          padding={[0, 0, 6, 0]}
          weight={1}
          maxLines={1}
        >
          {line().delta ?? ''}
        </Text>
      </Row>
      <Spacer weight={1} />
      <Chart
        testTag="pin-series"
        visible={line().series.length > 1}
        kind="area"
        height={34}
        series={line().series}
        min={line().floor}
        a11yLabel={`${props.pin.key}, as it changed since the app began to watch`}
      />
    </Card>
  )
}

/** The field a control writes, `null` when it writes the key itself. */
const fieldOf = (path: Path): string | null => (path.length ? String(path[0]) : null)

/**
 * A switch and its percentage, on a card or in a widget. Turning it on asks
 * first when a function reacts to the key, or may, and when the person marked
 * the pin so; turning it off never does.
 */
export function useFlag(props: { pin: Pin; pinned: Pinned }) {
  const [asking, setAsking] = createSignal(false)
  const [checking, setChecking] = createSignal(false)
  const [drag, setDrag] = createSignal<number | null>(null)
  const who = useWatchers(props.pinned.epoch, () => props.pin)
  const control = () => {
    const now = props.pinned.control()
    return now?.kind === 'switch' ? now : null
  }
  const turn = (to: boolean) => {
    setAsking(false)
    const now = control()
    if (now) void props.pinned.write(now.path, to)
  }
  const field = () => fieldOf(control()?.path ?? [])
  return {
    control,
    /** The field it turns on and off, when that is not the key itself. */
    field,
    /** The field, when its name doesn't say already that it turns the key on (`enabled`, `on`, `active`). */
    shown: () => {
      const name = field()
      return name === null || FLAG_NAMES.has(name.toLowerCase()) ? null : name
    },
    /** Its name for a screen reader. */
    label: () => [props.pin.key, field()].filter((name) => name !== null).join(', '),
    question: () => (field() === null ? 'Turn it on?' : `Turn ${field()} on?`),
    asking,
    /** Who reacts, in words; null when nobody is known to. */
    reaction: () => reaction(who.known()),
    enabled: () => iii.env.online && !asking() && !checking(),
    async press(to: boolean): Promise<void> {
      if (!to) return turn(false)
      const ask = () => props.pin.ask || !!who.known()?.total
      if (ask()) {
        setAsking(true)
        void who.read()
        return
      }
      // Somebody may listen since it was last read.
      setChecking(true)
      await who.read()
      setChecking(false)
      if (ask()) setAsking(true)
      else turn(true)
    },
    confirm: () => turn(true),
    cancel: () => setAsking(false),
    percent: () => drag() ?? control()?.share?.percent ?? null,
    slide: setDrag,
    slid(to: number): void {
      setDrag(null)
      const share = control()?.share
      if (share) void props.pinned.write(share.path, to)
    },
  }
}

/** A switch, with its percentage and who reacts to it (board S1): the switch alone at the end. */
export function PinSwitch(props: { pin: Pin; pinned: Pinned; open?: () => void }) {
  const flag = useFlag(props)
  const detail = () => [flag.shown(), !flag.asking() && flag.reaction()].filter(Boolean).join(' · ')
  return (
    <Card testTag="pin-flag" weight={1} gap={10} onPress={props.open}>
      <Row gap={12} align="center">
        <Column weight={1}>
          <PinName pin={props.pin} />
          <Text testTag="pin-detail" role="small" tone="secondary" maxLines={2} visible={detail() !== ''}>
            {detail()}
          </Text>
        </Column>
        <Switch
          testTag="pin-switch"
          a11yLabel={flag.label()}
          checked={flag.control()?.on ?? false}
          enabled={flag.enabled()}
          onChange={flag.press}
        />
      </Row>
      <Show when={flag.asking()}>
        <Row testTag="pin-ask" gap={8} align="center">
          <Text role="strong" weight={1}>
            {[flag.reaction(), flag.question()].filter(Boolean).join('. ')}
          </Text>
          <Button small kind="ghost" testTag="pin-cancel" onPress={flag.cancel}>
            Cancel
          </Button>
          <Button small kind="destructive" testTag="pin-confirm" onPress={flag.confirm}>
            Turn on
          </Button>
        </Row>
      </Show>
      <Show when={flag.control()?.share}>
        {(share) => (
          <Row gap={14} align="center">
            <Slider
              testTag="pin-share"
              weight={1}
              a11yLabel={`${share().path[0]} percent`}
              value={share().percent}
              min={0}
              max={100}
              step={Number.isInteger(share().percent) ? 1 : undefined}
              enabled={iii.env.online}
              onChange={flag.slide}
              onCommit={flag.slid}
            />
            <Text testTag="pin-percent" role="heading" width={56} align="end" maxLines={1}>
              {`${flag.percent() ?? 0}%`}
            </Text>
          </Row>
        )}
      </Show>
    </Card>
  )
}

/** A time, a text, a record in short (board S1), or the fields, without a frame. */
export function PinValue(props: { pin: Pin; pinned: Pinned }) {
  const at = () => {
    const now = props.pinned.control()
    return now?.kind === 'time' ? now.at : null
  }
  const text = () => {
    const now = props.pinned.control()
    return now?.kind === 'text' ? now.text || 'Empty text' : null
  }
  const record = () => {
    const now = props.pinned.control()
    return now?.kind === 'record' ? now : null
  }
  return (
    <Choose
      fallback={
        <Text testTag="pin-quiet" role="small" tone="muted">
          {quiet(props.pinned.value)}
        </Text>
      }
    >
      <Match when={at() !== null}>
        <Timestamp testTag="pin-time" at={at()} style="dateTime" role="heading" />
      </Match>
      <Match when={text() !== null}>
        <Text testTag="pin-text" role="heading" maxLines={3}>
          {text()}
        </Text>
      </Match>
      <Match when={record()}>
        {(record) => (
          <Column testTag="pin-record" gap={4}>
            <Row gap={8} align="center">
              <Show when={record().hue}>{(hue) => <StatusDot hue={hue()} />}</Show>
              <Text testTag="pin-title" role="heading" maxLines={2} weight={1}>
                {record().title}
              </Text>
            </Row>
            <For each={record().lines}>
              {(line) => (
                <Text testTag="pin-line" role="small" tone="secondary" maxLines={2}>
                  {line}
                </Text>
              )}
            </For>
            <Show when={record().at !== null}>
              <Timestamp testTag="pin-at" at={record().at} style="dateTime" role="small" tone="secondary" />
            </Show>
          </Column>
        )}
      </Match>
      <Match when={props.pinned.json() !== undefined}>
        <ValueView
          testTag="pin-fields"
          dense
          value={props.pinned.json()}
          hints={hintsFor(props.pinned.json() ?? null, nobody, props.pin.key)}
        />
      </Match>
    </Choose>
  )
}

/** One card of the board. `wide` says when it needs the whole line: a control or fields, not a figure. */
export function PinCard(props: { pin: Pin; channel: Channel; open: () => void; wide: (wide: boolean) => void }) {
  const pinned = usePin(props.channel, () => props.pin)
  const kind = createMemo(() => pinned.control()?.kind)
  createEffect(() => {
    const now = kind()
    if (now) props.wide(now === 'switch' || now === 'value')
  })
  return (
    <Choose
      fallback={
        <Card testTag="pin-card" weight={1} gap={8} onPress={props.open}>
          <PinName pin={props.pin} />
          <PinValue pin={props.pin} pinned={pinned} />
        </Card>
      }
    >
      <Match when={kind() === 'switch'}>
        <PinSwitch pin={props.pin} pinned={pinned} open={props.open} />
      </Match>
      <Match when={kind() === 'number'}>
        <PinNumber pin={props.pin} pinned={pinned} open={props.open} />
      </Match>
    </Choose>
  )
}
