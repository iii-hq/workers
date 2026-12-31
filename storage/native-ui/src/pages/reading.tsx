/** What a folder shows while it is read, and the line under its rows until all of them are there. */
import { Column, Show, Spinner, Text } from '@iii-dev/native-ui'
import type { Folder } from '../folder'
import { grouped } from '../words'

export const Reading = (props: { of: Folder; name: string }) => (
  <Column weight={1} align="center" justify="center" gap={12} padding={16}>
    <Spinner testTag="loading" />
    <Show when={props.of.slow()}>
      <Text testTag="loading-words" role="small" tone="muted" align="center">
        {`Reading ${props.name}. A large folder takes a moment the first time.`}
      </Text>
    </Show>
  </Column>
)

export const Still = (props: { of: Folder }) => (
  <Show when={props.of.reading() && props.of.seen() > 0}>
    <Text testTag="so-far" role="small" tone="muted" padding={[10, 16, 14, 16]}>
      {`${grouped(props.of.seen())} files so far, still reading`}
    </Text>
  </Show>
)
