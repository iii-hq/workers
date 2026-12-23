/**
 * Catalogue 6, pictures: an Image the host fetches, with a part of it, a
 * pointer and the person's own zoom; a RemoteScreen with the same; the
 * pictures of a Markdown; and an Image in a List template, its file, region
 * and point from the item.
 */
import {
  Column,
  createList,
  createSignal,
  defineApp,
  Image,
  itemHandler,
  List,
  Markdown,
  Page,
  type PictureRegion,
  RemoteScreen,
  regionAround,
  Text,
} from '@iii-dev/native-ui'

const shot = (path: string, key: string) => ({ fn: 'demo::file', payload: { path }, key })
const SMALL =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='

interface Click {
  id: string
  at: number
  shot: { fn: string; payload: { path: string }; key: string }
  around: PictureRegion
  where: { x: number; y: number }
}
const click = (id: string, x: number, y: number): Click => ({
  id,
  at: 1_797_603_960_000,
  shot: shot('delivery.jpg', 'd1'),
  around: regionAround(x, y, 0.25),
  where: { x, y },
})

function Root() {
  const [region, setRegion] = createSignal<PictureRegion | null>(regionAround(0.1, 0.53, 0.4, 0.3))
  const [said, setSaid] = createSignal('')
  const clicks = createList<Click>({ key: 'id', items: [click('c1', 0.1, 0.53), click('c2', 0.98, 0.5)] })
  const text = 'Before ![an error page](a.png) and after ![the address](b.png).\n\n![coming](c.png)'
  return (
    <Page title="Pictures">
      <Column gap={16}>
        <Image
          testTag="screen"
          src={SMALL}
          file={shot('delivery.jpg', 'd1')}
          aspect={1.6}
          region={region()}
          point={{ x: 0.1, y: 0.53, hue: 'blue' }}
          zoom
          onPress={(x, y) => {
            setSaid(`pressed ${x} ${y}`)
            setRegion(regionAround(x, y, 0.4, 0.3))
          }}
          onRegion={(x, y, w, h) => setSaid(`sees ${x} ${y} ${w} ${h}`)}
          onError={(message) => setSaid(message)}
        />
        <RemoteScreen
          testTag="remote"
          session="s1"
          wire={{ frames: { fn: 'demo::on-frame', args: { session_id: '$session' } } }}
          zoom
          region={region()}
          point={{ x: 0.1, y: 0.53, tone: 'danger' }}
          onRegion={(x, y, w, h) => setSaid(`remote ${x} ${y} ${w} ${h}`)}
        />
        <Markdown
          testTag="text"
          text={text}
          images={{
            'a.png': { file: shot('before.png', 'b1'), w: 390, h: 844 },
            'b.png': { src: SMALL, alt: 'The address stays', play: true },
            'c.png': { w: 640, h: 360 },
          }}
          onOpen={(address) => setSaid(`open ${address}`)}
          onLink={(href) => setSaid(`link ${href}`)}
        />
        <List
          testTag="clicks"
          source={clicks}
          templates={[
            (c) => (
              <Image
                file={c.shot}
                region={c.around}
                point={c.where}
                height={96}
                onPress={itemHandler((item: Click, x: number, y: number) => setSaid(`${item.id} ${x} ${y}`))}
              />
            ),
          ]}
        />
        <Text testTag="said">{said()}</Text>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
