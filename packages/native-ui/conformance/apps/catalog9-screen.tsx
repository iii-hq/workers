/**
 * Catalogue 9, a live screen under a bar: an app that declares none of it and
 * asks what the iii app draws. The bar lies on the foot of the screen and
 * goes small while the person reads on; a part of the page is marked, the
 * same on a still picture; and the conversation opens with words in its field.
 */
import {
  Column,
  createSignal,
  defineApp,
  Image,
  iii,
  Page,
  type PictureRegion,
  RemoteScreen,
  Text,
} from '@iii-dev/native-ui'

const SMALL =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='

function Root() {
  const news = () => iii.env.catalog >= 9
  const [small, setSmall] = createSignal(false)
  const [mark, setMark] = createSignal<PictureRegion | null>([0.1, 0.25, 0.5, 0.125])
  const [said, setSaid] = createSignal('')
  const ask = async () => {
    setMark(null)
    setSaid(`opened ${await iii.chat.open('s7', { text: 'Look at step 3' })}`)
  }
  return (
    <Page title="Screen">
      <Column gap={8}>
        <RemoteScreen
          testTag="remote"
          session="s1"
          wire={{ frames: { fn: 'demo::on-frame', args: { session_id: '$session' } } }}
          foot={news() ? (small() ? 32 : 72) : null}
          mark={mark()}
          onDrag={(way) => setSmall(way === 'up')}
        />
        <Image testTag="step" src={SMALL} mark={mark()} />
        <Text testTag="ask" onPress={ask}>
          Ask in Chat
        </Text>
        <Text testTag="said">{said()}</Text>
      </Column>
    </Page>
  )
}

defineApp({ pages: { root: Root } })
