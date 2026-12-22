/**
 * `onHold(phase)` is for a button that works while it is held: `start`, `out`
 * when the finger slides away (letting go now cancels), `back`, and always one
 * `release` or `cancel` at the end, also when the button leaves the page. A
 * short press is still `onPress`.
 */
import { Button, Column, createSignal, defineApp, type HoldPhase, IconButton, Page, Text } from '@iii-dev/native-ui'

const SAYS: Record<HoldPhase, string> = {
  start: 'Open while you hold it. Slide away to cancel.',
  back: 'Open while you hold it. Slide away to cancel.',
  out: 'Let go to cancel.',
  release: 'Closed.',
  cancel: 'Canceled: nothing was sent.',
}

function Root() {
  const [says, setSays] = createSignal('Hold it to open the channel.')
  const [taps, setTaps] = createSignal(0)
  return (
    <Page title="Button">
      <Column gap={16} padding={[48, 16]} align="center">
        <IconButton
          icon="volume-2"
          label="Hold to open the channel"
          size={72}
          onPress={() => setSays('Hold it: a tap is too short.')}
          onHold={(phase) => setSays(SAYS[phase])}
        />
        <Text tone="secondary">{says()}</Text>
        <Button onPress={() => setTaps(taps() + 1)} onHold={(phase) => phase === 'release' && setTaps(0)}>
          {`Tapped ${taps()} times; hold to start over`}
        </Button>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
