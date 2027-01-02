/** What is read, and the one thing to do: always in reach under it on a phone, right after it in the middle of a wider page. */

import { Column, Divider, type JSX, Row, Show } from '@iii-dev/native-ui'
import { Footed, low, room } from './parts'

/** One place for what is read, whatever the shape of the page: what was typed in it stays as the page turns. */
export function Centered(props: {
  children: JSX.Element
  foot: JSX.Element
  footed: boolean
  width?: number
  /** What a wide page has over it. */
  over?: number
  align?: 'center'
  testTag?: string
}) {
  const phone = () => room() === 'phone'
  return (
    <Footed
      testTag={props.testTag}
      padding={low() ? [12, 16, 8, 16] : phone() ? [20, 16, 24, 16] : [props.over ?? 40, 32, 40, 32]}
      foot={
        <Show when={props.footed && phone()}>
          <Divider />
          <Row gap={8} align="center" padding={[12, 16]} testTag="foot">
            {props.foot}
          </Row>
        </Show>
      }
    >
      <Column align={phone() ? undefined : 'center'}>
        <Column gap={low() ? 14 : phone() ? 24 : 32} width={props.width} align={phone() ? undefined : props.align}>
          {props.children}
          <Show when={props.footed && !phone()}>
            <Row testTag="foot">{props.foot}</Row>
          </Show>
        </Column>
      </Column>
    </Footed>
  )
}
