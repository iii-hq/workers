/**
 * RemoteScreen shows a live screen a worker streams (a headless browser): the
 * `wire` names the worker's functions; frames and gestures never pass through the VM.
 * The docs site's web host draws a static placeholder instead of a stream.
 */
import { Column, createSignal, defineApp, Page, RemoteScreen, Row, Segmented, Text } from '@iii-dev/native-ui'

/** Every function in the app's own namespace; `$name` values are filled in by the host. */
const WIRE = {
  frames: { fn: 'docs::browser::on-frame', args: { session_id: '$session', viewer: '$viewer' } },
  start: {
    fn: 'docs::browser::start',
    args: { session_id: '$session', width: '$w', height: '$h', scale: '$scale', mobile: '$mobile' },
  },
  stop: { fn: 'docs::browser::stop', args: { session_id: '$session', viewer: '$viewer' } },
  resize: { fn: 'docs::browser::resize', args: { session_id: '$session', width: '$w', height: '$h' } },
  input: {
    fn: 'docs::browser::input',
    args: {
      session_id: '$session',
      x: '$x',
      y: '$y',
      count: '$count',
      dx: '$dx',
      dy: '$dy',
      text: '$text',
      key: '$key',
    },
  },
}

function Root() {
  const [mode, setMode] = createSignal(0)
  const [status, setStatus] = createSignal('Waiting for the first frame')
  return (
    <Page title="RemoteScreen" subtitle="session demo-1" subtitleMono>
      <Column weight={1} gap={0}>
        <Row padding={[4, 16, 8, 16]} gap={8} align="center">
          <Segmented options={['interact', 'view']} selected={mode()} onSelect={setMode} compact />
          <Text role="small" tone="muted" weight={1} maxLines={1}>
            {status()}
          </Text>
        </Row>
        <RemoteScreen
          weight={1}
          session="demo-1"
          wire={WIRE}
          mode={mode() === 0 ? 'interact' : 'view'}
          mobile
          maxScale={2}
          placeholder="Connecting to the browser…"
          onReady={() => setStatus('Ready')}
          onFrame={(width, height, modeChanged) =>
            setStatus(`${width} × ${height}${modeChanged ? ', mode changed' : ''}`)
          }
          onLongPress={(x, y) => setStatus(`Long press at ${Math.round(x)}, ${Math.round(y)}`)}
          onKeyboard={(open) => setStatus(open ? 'Keyboard open' : 'Keyboard closed')}
          onError={(message) => setStatus(`Error: ${message}`)}
        />
      </Column>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
