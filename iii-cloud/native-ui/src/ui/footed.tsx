/** What a person does stays in reach under what they read, unless the page is too low for anything but reading. */

import { Column, Divider, type JSX, type Padding, Row, Scroll, Show } from '@iii-dev/native-ui'
import { low } from './parts'

/** One place for what is read, whatever the shape of the page: what was typed in it stays as the page turns. */
export function Footed(props: {
  children: JSX.Element
  foot: JSX.Element
  footed: boolean
  padding: Padding
  gap?: number
  /** Right after what is read: a wide page would have it at the other end of nothing. */
  after?: boolean
  align?: 'start' | 'center'
  testTag?: string
  /** The column in the middle of the page is this wide. */
  width?: number
}) {
  const inline = () => props.after || low()
  return (
    <Column weight={1} testTag={props.testTag}>
      <Scroll weight={1}>
        <Column align={props.width || props.align === 'center' ? 'center' : undefined} padding={props.padding}>
          <Column gap={props.gap ?? 24} width={props.width} align={props.align}>
            {props.children}
            <Show when={props.footed && inline()}>
              <Row testTag="foot">{props.foot}</Row>
            </Show>
          </Column>
        </Column>
      </Scroll>
      <Show when={props.footed && !inline()}>
        <Divider />
        <Row gap={8} align="center" padding={[12, 16]} testTag="foot">
          {props.foot}
        </Row>
      </Show>
    </Column>
  )
}
