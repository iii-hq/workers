/** Catalogue 6, the two new types: a Video with marks and a place to go to, a sealed HtmlView. */
import { Button, Column, createSignal, defineApp, HtmlView, Page, Text, Video } from '@iii-dev/native-ui'

const REPORT =
  '<!DOCTYPE html><title>Orders lost</title><p>28 lost. <a href="https://acme.test/482?a=1&amp;b=2">#482</a></p>'

function Root() {
  const [at, setAt] = createSignal<number>()
  const [said, setSaid] = createSignal('')
  return (
    <Page title="Media">
      <Column gap={16}>
        <Video
          testTag="video"
          src={{ fn: 'demo::file', payload: { path: 'checkout.mp4' }, key: 'v1' }}
          poster="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
          label="The checkout while the warehouse is off"
          seconds={14}
          aspect={0.46}
          marks={[{ at: 2.5, label: 'Off', tone: 'warning' }, { at: 10 }]}
          at={at()}
          loop
          onReady={() => setSaid('ready')}
          onTime={(seconds, playing) => setSaid(`${seconds} ${playing}`)}
          onError={setSaid}
        />
        <Button testTag="off" text="When it goes off" onPress={() => setAt(2.5)} />
        <HtmlView
          testTag="report"
          label="Orders lost with a slow warehouse"
          html={REPORT}
          height={240}
          onLink={(href) => setSaid(`link ${href}`)}
        />
        <HtmlView
          testTag="report-file"
          label="The same, from the worker"
          src={{ fn: 'demo::file', payload: { path: 'report.html' } }}
          onReady={() => setSaid('report ready')}
          onError={(message) => setSaid(`report ${message}`)}
        />
        <Text testTag="said">{said()}</Text>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
