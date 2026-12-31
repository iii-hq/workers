/** The page's name with the switch beside it, and "Bring a file". */
import { Button, iii, Row, Segmented, Show, Text } from '@iii-dev/native-ui'
import { isWide } from '../ui'

const PHONES = ['android', 'ios', 'ipados']

/** Before a title that is left empty: a Page has a place before its title and one at its far end, none right after it. */
export const Switch = (props: { second: boolean; shown: boolean; onSelect(second: boolean): void }) => (
  <Row gap={14} align="center">
    <Text role="heading">Storage</Text>
    <Show when={props.shown}>
      <Segmented
        testTag="reading"
        compact
        options={['Latest', 'Buckets']}
        selected={props.second ? 1 : 0}
        onSelect={(i: number) => props.onSelect(i === 1)}
      />
    </Show>
  </Row>
)

/** Nothing in the catalogue picks a file yet, so it is there and can't be pressed. */
export const Bring = () => (
  <Button testTag="bring" small icon="upload" enabled={false} visible={isWide() && !PHONES.includes(iii.env.platform)}>
    Bring a file
  </Button>
)
