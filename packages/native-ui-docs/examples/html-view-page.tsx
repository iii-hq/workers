/**
 * `page` lays a page out at a size of its own, whatever the box's, and scales
 * it to fit: a computer's screen on a phone, a phone's on a computer. With
 * `resize` a handle at each side changes that width, and stops by itself near
 * a named one. `onFrame` says the size as it is. A chip pressed again goes
 * back to its size after the person dragged a handle.
 */
import { Chip, createSignal, defineApp, For, HtmlView, Page, type PageSize, Row, Text } from '@iii-dev/native-ui'

const DEVICES = [
  { label: 'Phone', w: 390, h: 844 },
  { label: 'Tablet', w: 820, h: 1180 },
  { label: 'Computer', w: 1440, h: 900 },
]
const file = (path: string) => ({ fn: 'docs::shots::file', payload: { path }, key: '9f2c1ab' })

function Root() {
  const [page, setPage] = createSignal<PageSize>({ w: 390, h: 844, radius: 24 })
  const [size, setSize] = createSignal({ w: 390, scale: 1 })
  return (
    <Page
      title="Checkout"
      top={
        <Row gap={8} padding={[8, 16]} align="center">
          <For each={DEVICES}>
            {({ label, w, h }) => (
              <Chip selected={size().w === w} onPress={() => setPage({ w, h, radius: 24 })}>
                {label}
              </Chip>
            )}
          </For>
          <Text role="small" tone="secondary">
            {`${size().w} dp, at ${Math.round(size().scale * 100)} %`}
          </Text>
        </Row>
      }
    >
      <HtmlView
        weight={1}
        label="Checkout, playing"
        src={file('cart.html')}
        cover={file('cart.webp')}
        page={page()}
        resize={{ min: 320, max: 1440, stops: DEVICES }}
        onFrame={(w, _h, scale) => setSize({ w, scale })}
      />
    </Page>
  )
}

defineApp({ catalog: 7, pages: { root: Root } })
