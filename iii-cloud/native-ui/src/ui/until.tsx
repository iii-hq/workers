/** What has to be read before a page can say anything: until it is, and why it isn't. */

import { Button, Column, EmptyState, iii, type JSX, Show, Spinner } from '@iii-dev/native-ui'
import { why } from '../model/words'
import { again } from '../store'

interface What {
  testTag: string
  icon: string
  title: string
}
/** Why it couldn't be read, and once more. */
export const Refused = (props: What & { error: unknown; text?: string; onAgain?: () => void }) => (
  <EmptyState
    testTag={props.testTag}
    icon={props.icon}
    title={props.title}
    description={props.text ?? `${why(props.error)}.`}
    actions={
      <Button testTag="retry" small enabled={iii.env.online} onPress={() => (props.onAgain ?? again)()}>
        Try again
      </Button>
    }
  />
)
export const Until = (props: What & { error: unknown; text?: string; over?: JSX.Element }) => (
  <Column weight={1}>
    <Show
      when={props.error}
      fallback={
        <Column padding={32} align="center">
          <Spinner />
        </Column>
      }
    >
      {props.over}
      <Refused {...props} />
    </Show>
  </Column>
)
