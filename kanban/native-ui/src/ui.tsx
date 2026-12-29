/** The pieces the pages share. */

import type { Block } from '@iii-dev/native-ui'
import {
  Avatar,
  Blocks,
  type Bound,
  Button,
  Card,
  Column,
  createSignal,
  EmptyState,
  Icon,
  type IconName,
  iii,
  type JSX,
  onCleanup,
  Pin,
  type Prop,
  Row,
  Segmented,
  Show,
  Spinner,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import type { TicketRow } from './rows'
import { online } from './state'

export const isWide = (): boolean => iii.env.windowClass === 'wide'
/** The window in dp; a host that doesn't say is taken for a plain phone or a plain computer. */
export const room = (): number => iii.env.width || (isWide() ? 1320 : 390)
/** Room for a table with every column, and for a ticket with both its sides. */
export const isRoomy = (): boolean => isWide() && room() >= 1000

const later: (() => void)[] = []
const next = () => {
  try {
    later.shift()?.()
  } finally {
    if (later.length) setTimeout(next, 0)
  }
}
/**
 * False at first, true in a step of the script's own a moment after, one part at a time: what is on screen comes first,
 * and no step is long on a slow phone. `now`: true at once.
 */
export function inTurn(now: boolean): () => boolean {
  const [here, setHere] = createSignal(now)
  if (!now) {
    let live = true
    onCleanup(() => {
      live = false
    })
    later.push(() => live && setHere(true))
    if (later.length === 1) setTimeout(next, 0)
  }
  return here
}

/** What isn't the first thing a page is opened for: drawn in its turn, in a step of its own (`inTurn`). `now`: at once. */
export function Later(props: { now?: boolean; children: JSX.Element }) {
  const here = inTurn(!!props.now)
  return (
    <Show when={here()} fallback={<Column />}>
      {props.children}
    </Show>
  )
}

/** Where a page's words begin. */
export const EDGE = 16

/** A stage, or a project's colour. */
export const Swatch = (props: {
  block: Prop<readonly Block[]>
  label: Prop<string>
  size?: number
  visible?: Prop<boolean>
}) => (
  <Blocks
    size="tile"
    width={props.size ?? 12}
    height={props.size ?? 12}
    items={props.block}
    label={props.label}
    visible={props.visible}
    alignSelf="center"
  />
)

/** In a List template: who it is with, or a dashed ring. */
export const Face = (props: { row: Bound<TicketRow>; size: number }) => (
  <Row>
    <Avatar
      name={props.row.whoName}
      icon={props.row.whoIcon}
      hue={props.row.whoHue}
      size={props.size}
      a11yLabel={props.row.who}
      visible={props.row.somebody}
    />
    <Row width={props.size} justify="center" visible={props.row.nobody} a11yLabel={props.row.who}>
      <Icon name="circle-dashed" size={props.size - 2} tone="faint" />
    </Row>
  </Row>
)

/** How long ago, kept by the host: too small to pull the eye. */
export const Ago = (props: { at: Prop<number | null>; visible?: Prop<boolean> }) => (
  <Timestamp at={props.at as Prop<number>} style="short" role="idSmall" tone="muted" visible={props.visible} />
)

/** The one thing to do where there is nothing. `makes`: it is something new, which asks for the engine. */
interface Act {
  tag: string
  label: string
  run: () => unknown
  makes?: boolean
}
const ActButton = (props: Act) => (
  <Button
    testTag={props.tag}
    small
    kind={props.makes ? 'primary' : undefined}
    icon={props.makes ? 'plus' : undefined}
    enabled={!props.makes || online()}
    onPress={() => void props.run()}
  >
    {props.label}
  </Button>
)

/** A page or a lane with nothing in it: why, and what to do about it. */
export const Blank = (props: { tag: string; icon: IconName; title: string; words?: string; act?: Act }) => (
  <EmptyState
    testTag={props.tag}
    icon={props.icon}
    title={props.title}
    description={props.words}
    actions={<Show when={props.act}>{(act: () => Act) => <ActButton {...act()} />}</Show>}
  />
)

/** The same as a card among others: what the first one brings. */
export const First = (props: { tag: string; title: string; words: string; act: Act }) => (
  <Card testTag={props.tag} gap={10}>
    <Text role="strong">{props.title}</Text>
    <Text role="small" tone="secondary">
      {props.words}
    </Text>
    <Row>
      <ActButton {...props.act} />
    </Row>
  </Card>
)

/** One of a few, side by side. */
export const Choice = <T extends string>(props: {
  tag: string
  of: readonly { id: T; label: string }[]
  now: T
  onPick: (id: T) => void
  weight?: number
}) => (
  <Segmented
    testTag={props.tag}
    weight={props.weight}
    options={props.of.map((o) => o.label)}
    selected={props.of.findIndex((o) => o.id === props.now)}
    onSelect={(i: number) => props.of[i] && props.onPick(props.of[i].id)}
  />
)

/** In a List template: high or urgent; nothing for the rest. */
export const Priority = (props: { row: Bound<TicketRow> }) => (
  <Icon
    name={props.row.priorityIcon}
    tone={props.row.priorityTone}
    size={14}
    a11yLabel={props.row.priority}
    visible={props.row.hasPriority}
  />
)

/** In a List template: the mark before what is going on; it turns while somebody works. */
export const Going = (props: { row: Bound<TicketRow> }) => (
  <Row>
    <Spinner size={13} visible={props.row.busy} />
    <Icon name={props.row.lineIcon} size={14} tone={props.row.lineTone as never} visible={props.row.hasLineIcon} />
  </Row>
)

/** In a List template: the steps of its plan. */
export const PlanLine = (props: { row: Bound<TicketRow>; height: number; width?: number }) => (
  <Blocks
    size="line"
    height={props.height}
    width={props.width}
    hue="none"
    items={props.row.plan}
    label={props.row.planWords}
    visible={props.row.hasPlan}
  />
)

/** In a List template: the numbers of its milestones. */
export const Pins = (props: { row: Bound<TicketRow> }) => (
  <Row gap={4} visible={props.row.hasN0}>
    <Pin n={props.row.n0 as never} hue={props.row.pinHue as never} size={18} />
    <Pin n={props.row.n1 as never} hue={props.row.pinHue as never} size={18} visible={props.row.hasN1} />
    <Text role="small" tone="muted" text={props.row.nMore} visible={props.row.hasMore} />
  </Row>
)

/** In a List template: a section's title. */
export const SectionTitle = (props: { row: Bound<TicketRow> }) => (
  <Row gap={8} padding={[18, EDGE, 8, EDGE]}>
    <Text role="smallStrong" tone={props.row.headingTone} text={props.row.heading} />
    <Text role="small" tone="muted" text={props.row.count} />
  </Row>
)

/** Pull to refresh: the circle turns while `again` reads. */
export function usePull(again: () => Promise<unknown>) {
  const [refreshing, setRefreshing] = createSignal(false)
  return {
    get refreshing() {
      return refreshing()
    },
    onRefresh: () => {
      setRefreshing(true)
      const over = () => setRefreshing(false)
      void again().then(over, over)
    },
  }
}
