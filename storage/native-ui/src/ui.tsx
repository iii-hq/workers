/** The pieces the pages share. */
import {
  Band,
  type Bound,
  Box,
  Button,
  Column,
  EmptyState,
  For,
  type IconName,
  Image,
  iii,
  type JSX,
  type Prop,
  Row,
  Show,
  Text,
} from '@iii-dev/native-ui'
import type { Band as BandItem } from './bands'
import { BAR, type Bar, colour, NO_BAR, SHADE } from './face'
import type { Problem, Remedy } from './problem'
import { BARS, type Tile } from './tile'

/** Wide is a page of 600 or more; a host that doesn't say is taken for a plain phone or a plain computer. */
export const room = (): number => iii.env.width || (iii.env.windowClass === 'wide' ? 1280 : 390)
export const isWide = (): boolean => room() >= 600
/** One column and one row of the wall, in dp. A row is an eighth of what is under the page's header, 56 on a computer. */
export const unit = () => room() / (isWide() ? 12 : 6)
const row = (above: number) => (isWide() ? Math.max(88, ((iii.env.height || 900) - HEADER - above) / 8) : unit() * 0.98)
const HEADER = 56
export const gap = () => (isWide() ? 4 : 3)
/** How tall `n` rows are, without the gap under them. `above`: what of the page stands over the wall. */
export const tall = (n: number, above = 0) => Math.round(row(above) * n - gap())

export const SLOTS = ['p0', 'p1', 'p2', 'p3', 'p4'] as const
export type Slot = (typeof SLOTS)[number]

/** What fills a piece of `height` with a colour. */
const Fill = (props: { of: Prop<string>; height: number; visible?: Prop<boolean> }) => (
  <Image src={props.of} fit="cover" width={-1} height={props.height} visible={props.visible ?? true} />
)

/** As many rows of a table as fit in `height`. */
const Bars = (props: { of: Bound<Tile> | Tile; visible: Prop<boolean>; height: number; tall: boolean }) => (
  <Column visible={props.visible} gap={props.tall ? 10 : 6} width={-1}>
    {BARS.slice(0, Math.max(1, Math.floor((props.height - 22) / (props.tall ? 26 : 22)))).map((b) => {
      const bar = (props.of[b] ?? NO_BAR) as Bar
      return (
        <Row visible={bar.on} gap={8} align="center" width={-1}>
          <Text role="small" text={bar.word} maxLines={1} weight={2} width={0} />
          <Row weight={3} width={0} gap={6} align="center">
            <Column weight={bar.share} width={0}>
              <Image src={BAR} fit="cover" width={-1} height={props.tall ? 14 : 9} />
            </Column>
            <Text role="small" text={bar.value} maxLines={1} />
            <Column weight={bar.rest} width={0} />
          </Row>
        </Row>
      )
    })}
  </Column>
)

/**
 * The face of a file without a picture: its kind's colour, and what was read of it, or its ending and its name. A Band
 * only for its ink, the one dark one there is in both themes: the colour covers the Band's.
 */
export function FaceView(props: { of: Bound<Tile> | Tile; height: number }) {
  const t = props.of
  const lines = () => Math.max(1, Math.floor((props.height - 28) / 17))
  const words = (visible: Prop<boolean>, code: boolean) => (
    <Box height={props.height} width={-1}>
      <Fill of={t.back} height={props.height} />
      <Column visible={visible} height={props.height} width={-1} padding={14} gap={6}>
        <Text visible={t.titled} text={t.big} role="display" size={props.height > 170 ? 44 : 26} maxLines={1} />
        <Text visible={t.titled} text={t.name} role="smallStrong" maxLines={2} overflow="middle" />
        <Text visible={t.headed} text={t.head} role={props.height > 170 ? 'title' : 'strong'} maxLines={3} />
        <Text visible={t.worded} text={t.text} role="small" maxLines={Math.max(1, lines() - 3)} />
        <Show when={code}>
          <Text visible={t.coded} text={t.code} role="codeSmall" maxLines={lines()} />
          <Bars of={t} visible={t.barred} height={props.height} tall={props.height > 185} />
        </Show>
      </Column>
    </Box>
  )
  return (
    <>
      <Band visible={t.dark} height={props.height} width={-1}>
        {words(true, false)}
      </Band>
      <Box visible={t.light} height={props.height} width={-1}>
        {words(true, true)}
      </Box>
    </>
  )
}

/**
 * A piece of the wall, in a List template. What is pressed is an empty Text over it: of what can be tapped only a
 * Text, a Card and a row of a list tell a long press, and a Card has a border, corners and room of its own.
 * `height`: a template's own, so another window size sends no item again.
 */
export function Piece(props: {
  band: Bound<BandItem>
  slot: Slot
  height: number
  onPress(b: BandItem, slot: Slot): void
  onMenu(b: BandItem, slot: Slot): void
  children?: JSX.Element
  /** What is pressed on its own, over the piece. */
  over?: JSX.Element
}) {
  const t = () => props.band[props.slot] as unknown as Bound<Tile>
  return (
    // width 0: the desktop starts a share from what is inside when something in it fills, and then it isn't the share.
    <Box weight={t().w} width={0} visible={t().on} height={props.height}>
      <FaceView of={t()} height={props.height} />
      <Image src={t().back} file={t().file as never} visible={t().drawn} fit="cover" width={-1} height={props.height} />
      <Fill of={SHADE} height={props.height} visible={t().folds} />
      <Column visible={t().folds} width={-1} height={props.height} padding={14} justify="end">
        <Text role="display" size={40} text={t().more} maxLines={1} />
        <Text role="smallStrong" text={t().folder} maxLines={1} />
      </Column>
      {props.children}
      <Text
        text=" "
        width={-1}
        height={props.height}
        a11yLabel={t().said}
        onPress={(b: BandItem) => props.onPress(b, props.slot)}
        onLongPress={(b: BandItem) => props.onMenu(b, props.slot)}
      />
      {props.over}
    </Box>
  )
}

/** A label in the bottom corner of what is `height` tall: near-black, as wide as its words. */
export const Label = (props: {
  height: number
  wide: Prop<number>
  tall?: number
  visible?: Prop<boolean>
  children: JSX.Element
}) => (
  <Column height={props.height} width={-1} justify="end" align="start" visible={props.visible ?? true}>
    <Box height={props.tall ?? 54} width={props.wide}>
      <Fill of={colour('label')} height={props.tall ?? 54} />
      <Column height={props.tall ?? 54} width={-1} padding={[0, 14, 0, 14]} gap={2} justify="center" align="start">
        {props.children}
      </Column>
    </Box>
  </Column>
)

/** The large piece's three buttons, on a wide page. */
export const Ways = (props: {
  band: Bound<BandItem>
  height: number
  onOpen(b: BandItem): void
  onLink(b: BandItem): void
  onDownload(b: BandItem): void
}) => (
  <Column visible={props.band.ways} height={props.height} width={-1} justify="end" align="end">
    <Box height={40} width={264}>
      <Fill of={colour('label')} height={40} />
      <Row gap={0} height={40} width={-1} align="center" justify="spaceAround">
        <Button kind="ghost" small onPress={(b: BandItem) => props.onOpen(b)}>
          Open
        </Button>
        <Button kind="ghost" small onPress={(b: BandItem) => props.onLink(b)}>
          Copy link
        </Button>
        <Button kind="ghost" small icon="download" onPress={(b: BandItem) => props.onDownload(b)}>
          Download
        </Button>
      </Row>
    </Box>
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
