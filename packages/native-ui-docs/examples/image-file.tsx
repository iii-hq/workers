/**
 * A picture the worker has: the app itself calls the function in `file` for the
 * bytes, part by part, so a screenshot never passes through the script. `region`
 * shows a part of it, `point` draws a pointer, `zoom` lets the person enlarge
 * it, and `onPress` says where it was pressed, in fractions of the picture.
 * A chip pressed again goes back there after the person moved the picture:
 * `onRegion` is listened to, and the signal speaks each time it is set.
 */
import {
  Chip,
  Column,
  createSignal,
  defineApp,
  Image,
  Page,
  type PicturePoint,
  type PictureRegion,
  Row,
  regionAround,
  Scroll,
  Text,
} from '@iii-dev/native-ui'

/** docs::shots::file { path, offset, length } → { data, size, mime }. With a `key`, a hash, the app keeps the bytes. */
const SHOT = { fn: 'docs::shots::file', payload: { path: 'checkout.png' }, key: '9f2c1ab' }
const PHONE = 390 / 844

function Root() {
  const [point, setPoint] = createSignal<PicturePoint>({ x: 0.5, y: 0.86 })
  const [region, setRegion] = createSignal<PictureRegion | null>(regionAround(0.5, 0.86, 0.6, 0.3), { equals: false })
  const [view, setView] = createSignal<PictureRegion>([0, 0, 1, 1])
  return (
    <Page title="Image" subtitle="checkout.png" subtitleMono>
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Row gap={8}>
            <Chip selected={region() !== null} onPress={() => setRegion(regionAround(point().x, point().y, 0.6, 0.3))}>
              Where it was pressed
            </Chip>
            <Chip selected={region() === null} onPress={() => setRegion(null)}>
              The whole screen
            </Chip>
          </Row>
          <Image
            a11yLabel="The checkout after the button was pressed"
            file={SHOT}
            aspect={PHONE}
            height={360}
            width={-1}
            radius={12}
            region={region()}
            point={point()}
            zoom
            onPress={(x, y) => setPoint({ x, y })}
            onRegion={(...inView) => setView(inView)}
          />
          <Text role="code" tone="secondary">
            {`pointer ${point().x.toFixed(2)}, ${point().y.toFixed(2)} · in view ${view()
              .map((n) => n.toFixed(2))
              .join(', ')}`}
          </Text>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
