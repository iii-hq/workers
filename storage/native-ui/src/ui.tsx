/** The pieces the pages share. */
import {
  Band,
  type Bound,
  Box,
  Button,
  Card,
  Column,
  EmptyState,
  For,
  Icon,
  type IconName,
  Image,
  iii,
  itemHandler,
  type JSX,
  Row,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import type { Band as BandItem, Tile } from './bands'
import type { Problem, Remedy } from './problem'

/** Wide is a page of 600 or more; a host that doesn't say is taken for a plain phone or a plain computer. */
export const room = (): number => iii.env.width || (iii.env.windowClass === 'wide' ? 1280 : 390)
export const isWide = (): boolean => room() >= 600
/** One column and one row of the wall, in dp. */
export const unit = () => room() / (isWide() ? 12 : 6)
export const row = () => (isWide() ? Math.max(88, (iii.env.height || 900) / 8) : unit() * 0.98)
export const gap = () => (isWide() ? 4 : 3)
/** How tall `n` rows are, without the gap under them. */
export const tall = (n: number) => Math.round(row() * n - gap())

export const SLOTS = ['p0', 'p1', 'p2', 'p3', 'p4'] as const
export type Slot = (typeof SLOTS)[number]

/**
 * A piece of the wall, in a List template. A Card, because of what can be tapped only a Card, a Text and a row of a
 * list tell a long press. `height`: a template's own, so another window size sends no item again.
 */
export function Piece(props: {
  band: Bound<BandItem>
  slot: Slot
  height: number
  onPress(b: BandItem, slot: Slot): void
  onMenu(b: BandItem, slot: Slot): void
  children?: JSX.Element
}) {
  const t = () => props.band[props.slot] as unknown as Bound<Tile>
  return (
    <Card
      weight={t().w}
      visible={t().on}
      height={props.height}
      padding={0}
      gap={0}
      a11yLabel={t().said}
      onPress={(b: BandItem) => props.onPress(b, props.slot)}
      onLongPress={(b: BandItem) => props.onMenu(b, props.slot)}
    >
      <Box height={props.height} width={-1}>
        <Image
          file={t().file as never}
          visible={t().drawn}
          fit="cover"
          width={-1}
          height={props.height}
          onPress={itemHandler((b: BandItem, _x: number, _y: number) => props.onPress(b, props.slot))}
        />
        <Column visible={t().plain} height={-1} width={-1} padding={12} justify="spaceBetween" align="start">
          <Text role="heading" text={t().ending} maxLines={1} />
          <Row gap={6} align="center">
            <Icon name={t().icon} hue={t().hue} size={14} />
            <Text role="small" text={t().name} maxLines={1} overflow="middle" weight={1} />
          </Row>
        </Column>
        <Column visible={t().folds} width={-1} height={-1} justify="center" align="center">
          <Text role="display" text={t().more} />
          <Text role="small" text={t().name} maxLines={1} />
        </Column>
        {props.children}
      </Box>
    </Card>
  )
}

/** The large piece's label. */
export const Label = (props: { band: Bound<BandItem>; height: number }) => (
  <Column height={props.height} width={-1} justify="end">
    <Band padding={[10, 12, 10, 12]} gap={2}>
      <Text role="strong" text={props.band.title} maxLines={1} overflow="middle" />
      <Row gap={6}>
        <Text role="small" text={props.band.where} maxLines={1} />
        <Timestamp role="small" at={props.band.when} style="relative" />
      </Row>
    </Band>
  </Column>
)

const DO: Record<Remedy, { label: string; icon: IconName }> = {
  again: { label: 'Try again', icon: 'refresh-cw' },
  edit: { label: 'Edit bucket', icon: 'pencil' },
  buckets: { label: 'Back to buckets', icon: 'arrow-left' },
}

export const Trouble = (props: { of: Problem; onDo(what: Remedy): void }) => (
  <EmptyState
    testTag="problem"
    icon="triangle-alert"
    title={props.of.title}
    description={props.of.words}
    actions={
      <Row gap={8}>
        <For each={props.of.remedies}>
          {(r) => (
            <Button testTag={`do-${r}`} small icon={DO[r].icon} onPress={() => props.onDo(r)}>
              {DO[r].label}
            </Button>
          )}
        </For>
      </Row>
    }
  />
)

/** A line that asks nothing and may go away. */
export const Notice = (props: { tag: string; text: string; act?: { label: string; run(): void } }) => (
  <Row gap={10} align="center" padding={[8, 16, 8, 16]}>
    <Text testTag={props.tag} role="small" tone="secondary" weight={1}>
      {props.text}
    </Text>
    <Show when={props.act}>
      {(act) => (
        <Button testTag={`${props.tag}-do`} small onPress={() => act().run()}>
          {act().label}
        </Button>
      )}
    </Show>
  </Row>
)
