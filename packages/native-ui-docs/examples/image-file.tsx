/**
 * A picture the worker has: the app itself calls the function in `file` for the
 * bytes, part by part, so a screenshot never passes through the script. `region`
 * shows a part of it, `point` draws a pointer, `zoom` lets the person enlarge
 * it, and `onPress` says where it was pressed, in fractions of the picture.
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

/** docs::shots::file { path, offset, length } → { data, size, mime }. `key` names the bytes: with it the app keeps them. */
const SHOT = { fn: 'docs::shots::file', payload: { path: 'checkout.png' }, key: '9f2c1ab' }
const PHONE = 390 / 844

function Root() {
  const [point, setPoint] = createSignal<PicturePoint>({ x: 0.5, y: 0.86 })
  const [near, setNear] = createSignal(true)
  const [view, setView] = createSignal<PictureRegion>([0, 0, 1, 1])
  return (
    <Page title="Image" subtitle="checkout.png" subtitleMono>
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Row gap={8}>
            <Chip selected={near()} onPress={() => setNear(true)}>
              Where it was pressed
            </Chip>
            <Chip selected={!near()} onPress={() => setNear(false)}>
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
            region={near() ? regionAround(point().x, point().y, 0.6, 0.3) : null}
            point={point()}
            zoom
            onPress={(x, y) => setPoint({ x, y })}
            onRegion={(...region) => setView(region)}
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
