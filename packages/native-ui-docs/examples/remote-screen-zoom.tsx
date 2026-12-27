/**
 * A computer's screen on a phone: `zoom` enlarges it on the device (the remote
 * notices nothing, and a tap still goes to the place it touches), `region` goes
 * to a part of it, and `point` shows where the agent pressed.
 */
import { Chip, Column, createSignal, defineApp, Page, RemoteScreen, Row, regionAround, Text } from '@iii-dev/native-ui'

const WIRE = {
  frames: { fn: 'docs::computer::on-frame', args: { session: '$session' } },
  input: { fn: 'docs::computer::input', tap: { session: '$session', x: '$x', y: '$y', count: '$count' } },
}
/** Where the agent pressed last, in fractions of the screen. */
const PRESS = { x: 0.72, y: 0.31 }

function Root() {
  const [near, setNear] = createSignal(false)
  const [enlarged, setEnlarged] = createSignal(false)
  return (
    <Page title="RemoteScreen" subtitle="1920 × 1080">
      <Column weight={1}>
        <RemoteScreen
          weight={1}
          session="desk-1"
          wire={WIRE}
          mobile={false}
          placeholder="Connecting to the computer…"
          zoom
          region={near() ? regionAround(PRESS.x, PRESS.y, 0.3) : null}
          point={PRESS}
          onRegion={(_x, _y, w) => setEnlarged(w < 1)}
        />
        <Row gap={8} padding={[8, 16]} align="center">
          <Chip selected={near()} onPress={() => setNear(!near())}>
            Where it pressed
          </Chip>
          <Text role="small" tone="muted" weight={1} align="end">
            {enlarged() ? 'Drag to move' : 'Pinch to enlarge'}
          </Text>
        </Row>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
