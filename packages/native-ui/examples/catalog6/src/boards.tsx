/** Two screens as a worker would put the pieces together: a pull request's artifact, and somebody else's computer. */
import {
  Badge,
  Button,
  Card,
  Column,
  createSignal,
  Image,
  iii,
  ListRow,
  Markdown,
  Page,
  Row,
  regionAround,
  Scroll,
  Segmented,
  Slider,
  Text,
  usePage,
  Video,
} from '@iii-dev/native-ui'
import { CONFIRM, COUNTED, file, MARKS, PHONE, PICTURES } from './acme'
import { useNow } from './shared'
import { CART_SMALL, CHECKOUT_POSTER, DELIVERY_SMALL } from './stills'

const INTRO = `Recorded on staging with the warehouse off for 7 seconds. The same cart in every picture: two mugs and a lamp.

![The checkout on a computer](wide.webp)`
const VERSIONS = [
  { words: 'The first try', path: 'cart-before.png' },
  { words: 'A sentence, not a code', path: 'cart-stock.png' },
  { words: 'The button stays on', path: 'cart-after.png' },
]

export function ArtifactBoard() {
  const { params } = usePage()
  const [side, setSide] = createSignal(1)
  const [version, setVersion] = createSignal(3)
  const [at, setAt] = createSignal(1)
  const shown = () => (side() ? VERSIONS[version() - 1].path : 'cart-before.png')
  return (
    <Page
      title="Checkout with a slow warehouse"
      subtitle="acme/shop #482"
      shortcuts={[
        { id: 'before', keys: 'arrowleft', label: 'Show it before' },
        { id: 'after', keys: 'arrowright', label: 'Show it after' },
      ]}
      onShortcut={(id) => setSide(id === 'after' ? 1 : 0)}
    >
      <Scroll weight={1}>
        <Column gap={20} padding={16}>
          <Markdown
            testTag="ab-text"
            text={INTRO}
            images={{ 'wide.webp': { file: file('cart-wide.webp', 'wide-1'), w: 1280, h: 620 } }}
            onOpen={() => void iii.nav.push('zoom', { ...params })}
          />
          <Text role="heading">While it waits</Text>
          <Segmented testTag="ab-side" options={['Before', 'After']} selected={side()} onSelect={setSide} />
          <Row justify="center">
            <Image
              testTag="ab-picture"
              a11yLabel={side() ? 'After: the address is kept' : 'Before: an error page'}
              src={side() ? CART_SMALL : undefined}
              file={file(shown())}
              aspect={PHONE}
              height={420}
              radius={12}
              onPress={() => void iii.nav.push('zoom', { ...params, path: shown() })}
            />
          </Row>
          <Row gap={8} align="center">
            <Text weight={1} tone="secondary">{`Version ${version()} of 3: ${VERSIONS[version() - 1].words}`}</Text>
            <Badge variant={version() === 3 ? 'ok' : 'default'}>{version() === 3 ? 'newest' : 'older'}</Badge>
          </Row>
          <Slider min={1} max={3} step={1} marks={[1, 2, 3]} value={version()} onChange={setVersion} />
          <Text role="heading">Every step</Text>
          <Scroll testTag="ab-steps" axis="horizontal" snap="center" gap={12} at={at()} onSelect={setAt}>
            {PICTURES.map((p) => (
              <Image file={file(p.path)} aspect={PHONE} height={300} radius={10} a11yLabel={p.label} />
            ))}
          </Scroll>
          <Text
            testTag="ab-step"
            align="center"
            tone="secondary"
          >{`${at() + 1} of ${PICTURES.length}. ${PICTURES[at()].label}`}</Text>
          <Text role="heading">The recording</Text>
          <Video
            testTag="ab-video"
            src={file('checkout.mp4', 'checkout-1')}
            poster={CHECKOUT_POSTER}
            label="The checkout while the warehouse is off"
            seconds={14}
            marks={MARKS}
            height={420}
          />
        </Column>
      </Scroll>
    </Page>
  )
}

const CLICKS = [
  { id: 'c3', at: 0, title: 'Clicked “Confirm receipt”', detail: 'Nothing changed', where: CONFIRM },
  { id: 'c2', at: 21, title: 'Clicked “Confirm receipt”', detail: 'Nothing changed', where: CONFIRM },
  {
    id: 'c1',
    at: 48,
    title: 'Clicked the field under “Counted”',
    detail: 'The field is ready to type',
    where: COUNTED,
  },
]

export function ComputerBoard() {
  const now = useNow()
  const { params } = usePage()
  const [shown, setShown] = createSignal(CLICKS[0])
  const [near, setNear] = createSignal(true)
  return (
    <Page
      title="Sandbox"
      subtitle="Receives delivery 4418"
      bottom={
        <Row gap={8} padding={[8, 16]}>
          <Button kind="destructive">Stop</Button>
          <Button weight={1} kind="primary" icon="hand" onPress={() => void iii.nav.push('screen', { ...params })}>
            Take the wheel
          </Button>
        </Row>
      }
    >
      <Scroll weight={1}>
        <Column gap={12}>
          <Image
            testTag="cb-screen"
            a11yLabel="The screen of Sandbox"
            src={DELIVERY_SMALL}
            file={file('delivery.jpg', 'delivery-1')}
            aspect={1.6}
            width={-1}
            height={iii.env.windowClass === 'wide' ? 480 : 260}
            region={near() ? regionAround(shown().where.x, shown().where.y, 0.4, 0.3) : null}
            point={shown().where}
            zoom
          />
          <Row gap={8} padding={[0, 16]} align="center">
            <Text weight={1} role="small" tone="muted">
              Only watching, nothing is sent
            </Text>
            <Button testTag="cb-near" kind="ghost" small onPress={() => setNear((n) => !n)}>
              {near() ? 'Whole screen' : 'Near the click'}
            </Button>
          </Row>
          <Column padding={[0, 16]}>
            <Card tone="attention">
              <Text role="strong">Clicked there twice and nothing changed</Text>
              <Text tone="secondary">“Counted” is still empty.</Text>
            </Card>
          </Column>
          <Column>
            {CLICKS.map((c) => (
              <ListRow
                testTag={`cb-${c.id}`}
                time={now - c.at * 1000}
                hue={c.where === CONFIRM ? 'amber' : 'blue'}
                title={c.title}
                subtitle={c.detail}
                selected={shown() === c}
                onPress={() => {
                  setShown(c)
                  setNear(true)
                }}
              />
            ))}
          </Column>
        </Column>
      </Scroll>
    </Page>
  )
}
