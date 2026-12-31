/** The few shapes the pages share, made of the app's own pieces. */
import type { IconName, JSX } from '@iii-dev/native-ui'
import { Avatar, iii, Text } from '@iii-dev/native-ui'

/** The size of what stands before a row: a person's picture, or the tile of a channel, a machine. */
export const LEAD = 36

/** What is not a person, as the app draws its own rows: an icon on a quiet tile. */
export const Tile = (props: { icon: IconName; size?: number }) => (
  <Avatar name="" shape="rounded" icon={props.icon} size={props.size ?? LEAD} />
)

/** The name of a part of a page. Only names: this role is drawn in capitals, and a sentence would shout. */
export const Section = (props: { children: string }): JSX.Element => (
  <Text role="micro" tone="muted" padding={[18, 16, 6, 16]} text={props.children} />
)

/** A column to read in does not grow with a tablet. An older app does not say how wide it is: there it fills. */
export const reading = () => (iii.env.width > 0 ? Math.min(480, iii.env.width) : -1)

/** What a conversation is read and written in, as wide as in the app's own Chat, and how wide a card in it gets. */
const COLUMN = 720
const CARD = 440
/** The list beside an open conversation, with its line: 360 on a tablet, a little less on a computer. */
const LIST = 361
/** The room at each side of a conversation, so that its lines stay as long as in the Chat and in the middle. */
export const sides = (beside: boolean) => {
  const { width, windowClass } = iii.env
  return Math.max(12, Math.floor((width - (beside && windowClass === 'wide' ? LIST : 0) - COLUMN) / 2))
}
/** A link's page or a file is no wider than it is worth. On a phone, or where the app does not say, it takes the line. */
export const cardWidth = () => {
  const { width, windowClass } = iii.env
  return windowClass === 'wide' && width > 0 ? Math.min(CARD, width - LIST - 80) : null
}

export const firstName = (name: string) => name.split(' ')[0] || name
