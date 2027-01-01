import { Icon, Row, Show, Text } from '@iii-dev/native-ui'
import { pausedWords } from '../../ui/src/people'
import type { Conversation } from './api'
import { people } from './state'

/** Over the field: who writes to somebody that takes no notices now knows it before they wait for an answer. */
export const Paused = (props: { conversation: Conversation }) => {
  const words = () => pausedWords(props.conversation, people())
  return (
    <Show when={words()}>
      <Row gap={8} align="center">
        <Icon name="moon" size={14} tone="muted" />
        <Text testTag="paused" role="small" tone="secondary" weight={1} text={words() ?? ''} />
      </Row>
    </Show>
  )
}
