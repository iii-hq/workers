/** The pieces the pages share. */

import {
  Avatar,
  Blocks,
  type Bound,
  createSignal,
  Icon,
  iii,
  type Prop,
  Row,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import type { TicketRow } from './rows'
import type { Block } from './stages'

export const isWide = (): boolean => iii.env.windowClass === 'wide'
/** The window in dp; a host that doesn't say is taken for a plain phone or a plain computer. */
export const room = (): number => iii.env.width || (isWide() ? 1320 : 390)
/** Room for a table with every column, and for a ticket with both its sides. */
export const isRoomy = (): boolean => isWide() && room() >= 1000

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

/** In a List template: how long ago, kept by the host. */
export const Ago = (props: { at: Prop<number | null>; visible?: Prop<boolean> }) => (
  <Timestamp at={props.at as Prop<number>} style="short" role="idSmall" tone="muted" visible={props.visible} />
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
