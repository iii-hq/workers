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

export const firstName = (name: string) => name.split(' ')[0] || name
