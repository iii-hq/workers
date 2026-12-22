/** Pieces the pages share. */

import { Badge, Box, Card, Column, Icon, Image, type JSX, ListRow, Row, Show, Text } from '@iii-dev/native-ui'
import type { Action, Outcome } from '../state'
import { clock } from '../words'

/** `THE OTHERS`, with a note at the end of the line. */
export function Section(props: { title: string; note?: string; children?: JSX.Element }) {
  return (
    <Row padding={[20, 16, 6, 16]} gap={8} align="center">
      <Text role="idSmall" tone="muted" weight={1} maxLines={1}>
        {props.title.toUpperCase()}
      </Text>
      <Show when={props.note}>
        <Text role="small" tone="muted">
          {props.note}
        </Text>
      </Show>
      {props.children}
    </Row>
  )
}

/** A warning a person can act on: one press, the whole card. */
export function Warning(props: { title: string; detail?: string; onPress: () => void; testTag: string }) {
  return (
    <Card tone="attention" onPress={props.onPress} testTag={props.testTag}>
      <Row gap={12} align="center">
        <Icon name="triangle-alert" size={20} tone="attention" />
        <Column weight={1} gap={2}>
          <Text role="strong">{props.title}</Text>
          <Show when={props.detail}>
            <Text role="small" tone="muted">
              {props.detail}
            </Text>
          </Show>
        </Column>
        <Icon name="chevron-right" size={18} tone="muted" />
      </Row>
    </Card>
  )
}

/** The largest box of the desktop's shape inside `width` x `maxHeight`. */
export function fitBox(w: number, h: number, width: number, maxHeight: number): { width: number; height: number } {
  if (w <= 0 || h <= 0) return { width, height: Math.min(Math.round(width * 0.625), maxHeight) }
  const scale = Math.min(width / w, maxHeight / h)
  return { width: Math.round(w * scale), height: Math.round(h * scale) }
}

const RING = 30

/** A picture of a desktop, with a ring where the action landed. */
export function Shot(props: {
  src: string | null
  desktop: { width: number; height: number }
  width: number
  maxHeight: number
  point?: { x: number; y: number } | null
  radius?: number
  testTag?: string
}) {
  const box = () => fitBox(props.desktop.width, props.desktop.height, props.width, props.maxHeight)
  const ring = () => {
    const p = props.point
    const { width, height } = props.desktop
    if (!p || width <= 0 || height <= 0) return null
    const at = (v: number, of: number, size: number) =>
      Math.round(Math.min(Math.max((v / of) * size - RING / 2, 0), Math.max(size - RING, 0)))
    return { x: at(p.x, width, box().width), y: at(p.y, height, box().height) }
  }
  return (
    <Box width={box().width} height={box().height} contentAlign="topStart" testTag={props.testTag}>
      <Show
        when={props.src}
        fallback={
          <Column width={-1} height={-1} align="center" justify="center" gap={6}>
            <Icon name="monitor" size={22} tone="dim" />
            <Text role="small" tone="faint">
              No picture
            </Text>
          </Column>
        }
      >
        <Image src={props.src ?? ''} width={box().width} height={box().height} fit="cover" radius={props.radius ?? 0} />
      </Show>
      <Show when={props.src && ring()}>
        <Column padding={[ring()?.y ?? 0, 0, 0, ring()?.x ?? 0]}>
          <Icon name="circle-dot" size={RING} tone="attention" />
        </Column>
      </Show>
    </Box>
  )
}

const OUTCOMES: Record<Outcome, string> = {
  waiting: 'Looking at the screen…',
  changed: 'The screen changed',
  nothing: 'Nothing changed',
  quiet: '',
  unknown: '',
}

export const outcomeOf = (a: Action): string => OUTCOMES[a.outcome]

/** What an action row says, for a `List` or a row of its own. */
export interface ActionRowItem {
  key: string
  time: string
  title: string
  detail: string
  nothing: boolean
  selected: boolean
}

export function actionItem(a: Action, prefix = '', selected = false): ActionRowItem {
  const who = a.mine ? 'You' : prefix
  const nothing = a.outcome === 'nothing' && !a.mine
  return {
    key: a.key,
    time: clock(a.at),
    title: a.title,
    // The badge says it already.
    detail: [who, nothing ? '' : outcomeOf(a)].filter(Boolean).join('. '),
    nothing,
    selected,
  }
}

/** One action: when, what, and whether the screen changed. `item` fields may be bound to a List's items. */
export function ActionRow(props: { item: ActionRowItem; onPress: (item?: ActionRowItem) => void }) {
  return (
    <ListRow
      title={props.item.title}
      subtitle={props.item.detail}
      selected={props.item.selected}
      onPress={props.onPress}
      leading={<Text role="idSmall" tone="muted" text={props.item.time} />}
      trailing={<Badge variant="warn" visible={props.item.nothing} text="Nothing changed" />}
    />
  )
}
