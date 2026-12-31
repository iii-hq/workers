/** The few shapes the pages share, made of the app's own pieces. */
import type { IconName, JSX, Prop } from '@iii-dev/native-ui'
import {
  Avatar,
  Box,
  Button,
  Column,
  Divider,
  EmptyState,
  Image,
  iii,
  Row,
  Spinner,
  StatusDot,
  Text,
} from '@iii-dev/native-ui'
import type { Conversation, PersonRef } from './api'
import { digitsOf, faceOf } from './face'
import { me } from './state'

/** The size of what stands before a row: a person's picture, or the tile of a channel, a machine. */
export const LEAD = 36

/** Of an item of a List, or as it is. */
type Drawn<T> = { readonly [K in keyof T]: Prop<T[K]> }

/** What stands before a row: somebody's face, or an icon on a quiet tile. */
export interface Look {
  who: string
  /** Null: the app draws the face, or the icon. */
  face: string | null
  icon: IconName | null
  shape: 'circle' | 'rounded'
}

export const NO_LOOK: Look = { who: '', face: null, icon: null, shape: 'rounded' }

export const lookOfPerson = (p: PersonRef, size = LEAD): Look => ({
  who: p.display_name,
  face: faceOf(p, size),
  icon: null,
  shape: 'circle',
})

export const glyphOf = (kind: Conversation['kind']): IconName =>
  kind === 'direct' ? 'users' : kind === 'private' ? 'lock' : 'hash'

/** The one other person of a direct message, or the person themselves in the one with nobody else. */
export function otherOf({ kind, people }: Pick<Conversation, 'kind' | 'people'>): PersonRef | undefined {
  const others = people.filter((p) => p.name !== me()?.name)
  return kind === 'direct' && others.length < 2 ? (others[0] ?? people[0]) : undefined
}

export function lookOf(c: Pick<Conversation, 'kind' | 'people'>, size = LEAD): Look {
  const one = otherOf(c)
  return one
    ? lookOfPerson(one, size)
    : { ...NO_LOOK, icon: glyphOf(c.kind), shape: c.kind === 'direct' ? 'circle' : 'rounded' }
}

/** Before a row. The item of a List is a `Look`, too. */
export const Lead = (props: {
  row: Drawn<Look>
  size?: number
  status?: Prop<'ok' | null>
  visible?: Prop<boolean>
}) => (
  <Avatar
    visible={props.visible ?? true}
    name={props.row.who}
    image={props.row.face}
    icon={props.row.icon}
    shape={props.row.shape}
    status={props.status}
    size={props.size ?? LEAD}
  />
)

export const Face = (props: { of: PersonRef; size?: number; status?: 'ok' | null }) => (
  <Avatar
    name={props.of.display_name}
    image={faceOf(props.of, props.size ?? LEAD)}
    status={props.status}
    size={props.size ?? LEAD}
  />
)

/** What is not a person, as the app draws its own rows: an icon on a quiet tile. */
export const Tile = (props: { icon: Prop<IconName>; size?: number }) => (
  <Avatar name="" shape="rounded" icon={props.icon} size={props.size ?? LEAD} />
)

/**
 * An agent or a program: two eyes in a square of the ink, which the app has as the sign of a pause on its main button. As
 * a person's face, it leads to whose it is.
 */
export const Bot = <T,>(props: { onPress?: (item: T) => void }) => (
  <Button
    small
    kind="primary"
    icon="pause"
    a11yLabel={props.onPress ? 'Whose it is' : 'An agent'}
    onPress={props.onPress as () => void}
  />
)

/** How many wait for the person, for a row to carry: the digits as a picture, and what they are for who hears them. */
export interface Counted {
  digits: string | null
  counted: string
  hasCount: boolean
}
export const counted = (count: number, of = 'unread'): Counted => ({
  digits: count > 0 ? digitsOf(count) : null,
  counted: `${count} ${of}`,
  hasCount: count > 0,
})

/** Black digits on the chat's own colour, in both themes. A `Badge` has only a tint of it, and `Text` no black. */
export const Count = (props: { row: Drawn<Counted> }) => (
  <Box testTag="count" visible={props.row.hasCount} width={20} height={20}>
    <StatusDot hue="teal" size={20} />
    <Image src={props.row.digits} width={20} height={20} a11yLabel={props.row.counted} />
  </Box>
)

/** The name of a part of a page. Only names: this role is drawn in capitals, and a sentence would shout. */
export const Section = (props: { children: string }): JSX.Element => (
  <Text role="micro" tone="muted" padding={[18, 16, 6, 16]} text={props.children} />
)

/** What there is of these, in one line. */
type Part = string | false | null | undefined
export const joined = (by: string, ...parts: readonly Part[]) => parts.filter(Boolean).join(by)
export const dots = (...parts: readonly Part[]) => joined(' · ', ...parts)

export const Loading = () => <Spinner padding={32} />

/** In place of what could not be read. */
export const NotRead = (props: { testTag?: string; title?: string; why: string | null; onAgain: () => void }) => (
  <EmptyState
    testTag={props.testTag}
    icon="circle-alert"
    title={props.title ?? 'This could not be read'}
    description={props.why ?? ''}
    actions={
      <Button testTag="again" onPress={props.onAgain}>
        Try again
      </Button>
    }
  />
)

/** A column to read in does not grow with a tablet. An older app does not say how wide it is: there it fills. */
export const reading = () => (iii.env.width > 0 ? Math.min(480, iii.env.width) : -1)

export const isWide = () => iii.env.windowClass === 'wide'

/**
 * On a computer each column has a head of its own, as tall as the others': the app's one bar would stand over the list
 * and the conversation. A phone and a tablet keep the app's bar, where Back and the button that folds the list are.
 */
export const hasHeads = () => isWide() && (iii.env.platform === 'macos' || iii.env.platform === 'web')

/** How wide a conversation is read and written in, as in the ADE, and how wide a link's page and a file in it get. */
const COLUMN = 760
export const CARD = 400
export const FILE = 340
export const QUESTION = 560
/** How tall the colour of an answer is, with its number and those who chose it on it. */
export const tall = () => (isWide() ? 112 : 100)
/** The list beside an open conversation, with its line. */
const list = () => (hasHeads() ? 321 : 361)
/** The thread beside the conversation, with its line, and the least that is left to read the conversation in. */
export const THREAD = 372
const LEAST = 480

/** A thread stands beside its conversation where both have room. */
export const hasRoom = () => hasHeads() && iii.env.width - list() - THREAD - 1 >= LEAST

/** The room at each side of a conversation, so that its lines stay as long as in the Chat and in the middle. */
export function sides(beside: boolean, thread = false): number {
  return Math.max(isWide() ? 30 : 14, Math.floor((columnWidth(beside, thread) - COLUMN) / 2))
}
/** A window made narrower is so for a moment before the app folds the list away: nothing can be drawn less wide. */
const LEAST_COLUMN = 280
/** How wide the column of a conversation is, with its sides. An older app does not say it: there it is a small one. */
export const columnWidth = (beside: boolean, thread = false) =>
  Math.max(
    LEAST_COLUMN,
    (iii.env.width || (isWide() ? 900 : 360)) - (beside && isWide() ? list() : 0) - (thread ? THREAD + 1 : 0),
  )
/** The field goes nearer to the edge than the words where there is little room. */
export const fieldSide = (side: number) => (side < 30 ? 10 : side)

/** The head of a column on a computer: a tile, the title, what is under it, and the buttons. */
export const Head = (props: {
  testTag: string
  title: string
  subtitle: string | null
  leading?: JSX.Element
  onTitle?: () => void
  /** The room before it and after it. */
  sides: [number, number]
  children: JSX.Element
}) => (
  <Column gap={0}>
    <Row height={64} gap={12} padding={[0, props.sides[1], 0, props.sides[0]]} align="center">
      {props.leading}
      <Column weight={1} gap={0}>
        <Text testTag={props.testTag} role="heading" maxLines={1} text={props.title} onPress={props.onTitle} />
        <Text
          visible={!!props.subtitle}
          role="small"
          tone="muted"
          maxLines={1}
          text={props.subtitle ?? ''}
          onPress={props.onTitle}
        />
      </Column>
      {props.children}
    </Row>
    <Divider />
  </Column>
)

export const firstName = (name: string) => name.split(' ')[0] || name
