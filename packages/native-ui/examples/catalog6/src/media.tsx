/** The pages of what the worker has and the app fetches: Image, RemoteScreen, Markdown's pictures, Video, HtmlView. */
import {
  Button,
  Chip,
  Column,
  createSignal,
  HtmlView,
  Image,
  type JSX,
  Markdown,
  Page,
  type PictureRegion,
  RemoteScreen,
  Row,
  Text,
  usePage,
  Video,
} from '@iii-dev/native-ui'
import { ARTICLE, ARTICLE_IMAGES, CONFIRM, COUNTED, file, MARKS, PHONE, PLACES } from './acme'
import { Section, Sheet } from './shared'
import { CART_SMALL, CHECKOUT_POSTER, DELIVERY_SMALL } from './stills'

const two = (n: number) => n.toFixed(2)
const place = (x: number, y: number) => `${two(x)}, ${two(y)}`
const regionText = (r: PictureRegion) => r.map(two).join(', ')

// ── Image ───────────────────────────────────────────────────────────────────

export function ImagePage() {
  const [last, setLast] = createSignal('none')
  const [at, setAt] = createSignal(1)
  const failed = (name: string) => (message: string) => setLast(`${name}: ${message}`)
  return (
    <Sheet title="Image" tag="im" last={last()}>
      <Section title="FROM THE WORKER, ITS SHAPE KEPT WHILE IT COMES">
        <Row gap={12}>
          <Image testTag="im-file" file={file('cart-after.png', 'after-1')} aspect={PHONE} width={120} radius={8} />
          <Image
            testTag="im-sharp"
            src={CART_SMALL}
            file={file('cart-after.png')}
            aspect={PHONE}
            width={120}
            radius={8}
          />
          <Image testTag="im-loading" file={file('never.png')} aspect={PHONE} width={120} radius={8} />
        </Row>
      </Section>
      <Section title="NO SIZE GIVEN: ITS OWN, NO WIDER THAN THE PAGE">
        <Image testTag="im-natural" file={file('cart-wide.webp', 'wide-1')} />
        <Image testTag="im-gif" file={file('two-frames.gif')} />
      </Section>
      <Section title="A PART OF IT">
        <Row gap={8} wrap>
          {PLACES.map((p, i) => (
            <Chip testTag={`im-place-${p.id}`} selected={at() === i} onPress={() => setAt(i)}>
              {p.label}
            </Chip>
          ))}
        </Row>
        <Image
          testTag="im-region"
          file={file('delivery.jpg', 'delivery-1')}
          height={180}
          region={PLACES[at()].region}
          point={CONFIRM}
        />
      </Section>
      <Section title="A PART WITH NO HEIGHT: AS TALL AS THE PART ASKS">
        <Image testTag="im-region-free" file={file('delivery.jpg', 'delivery-1')} region={[0.02, 0.45, 0.45, 0.15]} />
      </Section>
      <Section title="A PHONE’S SCREEN IN A SMALL FRAME: ITS MIDDLE, ITS TOP">
        <Row gap={12}>
          <Image
            testTag="im-cover"
            file={file('cart-after.png', 'after-1')}
            fit="cover"
            width={140}
            height={100}
            radius={8}
          />
          <Image
            testTag="im-top"
            file={file('cart-after.png', 'after-1')}
            fit="cover"
            anchor="top"
            width={140}
            height={100}
            radius={8}
          />
        </Row>
      </Section>
      <Section title="PRESSED, WITH BARS AT ITS SIDES">
        <Image
          testTag="im-press"
          file={file('cart-after.png', 'after-1')}
          height={240}
          width={-1}
          onPress={(x, y) => setLast(`pressed ${place(x, y)}`)}
        />
      </Section>
      <Section title="POINTERS: A TONE, A HUE, OUT OF VIEW">
        <Row gap={8}>
          <Image
            weight={1}
            testTag="im-point-tone"
            file={file('delivery.jpg', 'delivery-1')}
            point={{ ...COUNTED, tone: 'danger' }}
          />
          <Image
            weight={1}
            testTag="im-point-hue"
            file={file('delivery.jpg', 'delivery-1')}
            point={{ ...COUNTED, hue: 'purple' }}
          />
          <Image
            weight={1}
            testTag="im-point-out"
            file={file('delivery.jpg', 'delivery-1')}
            region={[0, 0, 0.3, 0.3]}
            point={COUNTED}
          />
        </Row>
      </Section>
      <Section title="WHAT CAN’T BE SHOWN">
        <Image testTag="im-missing" height={96} width={-1} file={file('missing.png')} onError={failed('missing')} />
        <Image testTag="im-too-big" height={96} width={-1} file={file('too-big.png')} onError={failed('too big')} />
        <Image testTag="im-text" height={96} width={-1} file={file('notes.txt')} onError={failed('text')} />
        <Image testTag="im-torn" height={96} width={-1} file={file('torn.png')} onError={failed('torn')} />
        <Image testTag="im-other" height={96} width={-1} file={{ fn: 'other::file' }} onError={failed('other')} />
        <Image
          testTag="im-keeps-src"
          height={96}
          src={CART_SMALL}
          file={file('missing.png')}
          onError={failed('keeps src')}
        />
      </Section>
    </Sheet>
  )
}

/** One picture, all of the page: `path` in the params says which. The same button again goes back to the same place. */
export function ZoomPage() {
  const { params } = usePage()
  const path = typeof params.path === 'string' ? params.path : 'delivery.jpg'
  const [region, setRegion] = createSignal<PictureRegion | null>(null, { equals: false })
  const [last, setLast] = createSignal('none')
  const near = PLACES[1].region
  return (
    <Page title="Image, enlarged">
      <Image
        testTag="zm-picture"
        a11yLabel={path}
        weight={1}
        width={-1}
        file={file(path)}
        region={region()}
        point={path === 'delivery.jpg' ? CONFIRM : null}
        zoom
        onRegion={(...r) => setLast(regionText(r))}
      />
      <Row gap={8} padding={16} align="center">
        <Text testTag="zm-last" weight={1} role="code" tone="secondary">
          {last()}
        </Text>
        <Button testTag="zm-near" small onPress={() => setRegion(near)}>
          The button
        </Button>
        <Button testTag="zm-whole" small onPress={() => setRegion(null)}>
          All
        </Button>
      </Row>
    </Page>
  )
}

// ── RemoteScreen ────────────────────────────────────────────────────────────

const WIRE = {
  frames: { fn: 'catalog6::on-frame', args: { session_id: '$session' } },
  seed: { fn: 'catalog6::screen::frame', args: { session_id: '$session', since_frame: '$seq' } },
  start: { fn: 'catalog6::screen::start', args: { session_id: '$session', viewer_id: '$viewer' } },
  input: {
    fn: 'catalog6::screen::input',
    tap: { kind: 'click', x: '$x', y: '$y', count: '$count' },
    scroll: { kind: 'scroll', x: '$x', y: '$y', dx: '$dx', dy: '$dy' },
  },
}

export function ScreenPage() {
  const [region, setRegion] = createSignal<PictureRegion | null>(null, { equals: false })
  const [pointer, setPointer] = createSignal(false)
  const [last, setLast] = createSignal('none')
  return (
    <Page title="RemoteScreen, enlarged">
      <RemoteScreen
        testTag="rs-screen"
        weight={1}
        session="sandbox"
        wire={WIRE}
        placeholder="The screen of Sandbox"
        zoom
        region={region()}
        point={pointer() ? CONFIRM : null}
        onRegion={(...r) => setLast(regionText(r))}
      />
      <Row gap={8} padding={16} align="center" wrap>
        <Text testTag="rs-last" role="code" tone="secondary">
          {last()}
        </Text>
        <Button testTag="rs-near" small onPress={() => setRegion([0, 0.4, 0.4, 0.3])}>
          Near
        </Button>
        <Button testTag="rs-whole" small onPress={() => setRegion(null)}>
          All
        </Button>
        <Button testTag="rs-point" small onPress={() => setPointer((p) => !p)}>
          Pointer
        </Button>
      </Row>
    </Page>
  )
}

// ── Markdown ────────────────────────────────────────────────────────────────

export function MarkdownPage() {
  const [last, setLast] = createSignal('none')
  return (
    <Sheet title="Markdown with pictures" tag="md" last={last()}>
      <Markdown
        testTag="md-article"
        text={ARTICLE}
        images={ARTICLE_IMAGES}
        onOpen={(address) => setLast(`open ${address}`)}
        onLink={(href) => setLast(`link ${href}`)}
      />
      <Section title="NOBODY LISTENS TO OPEN: ONLY THE LINK PRESSES">
        <Markdown
          testTag="md-links"
          text={'![After](a.png)\n\n[![The run](b.png)](https://acme.test/runs/9f2c1ab)'}
          images={{
            'a.png': { src: CART_SMALL, w: 120, h: 260 },
            'b.png': { file: file('two-frames.gif'), w: 200, h: 120 },
          }}
          onLink={(href) => setLast(`link ${href}`)}
        />
      </Section>
      <Section title="NO IMAGES: AS BEFORE, THE ALT TEXT">
        <Markdown testTag="md-plain" text="Before ![an error page](a.png) and after." />
      </Section>
    </Sheet>
  )
}

// ── Video ───────────────────────────────────────────────────────────────────

export function VideoPage() {
  const [last, setLast] = createSignal('none')
  // The mark picked last can be picked again.
  const [at, setAt] = createSignal<number | null>(null, { equals: false })
  const failed = (name: string) => (message: string) => setLast(`${name}: ${message}`)
  return (
    <Sheet title="Video" tag="vd" last={last()}>
      <Section title="14 S WITH SOUND, THREE MARKS">
        <Video
          testTag="vd-checkout"
          src={file('checkout.mp4', 'checkout-1')}
          poster={CHECKOUT_POSTER}
          label="The checkout while the warehouse is off"
          seconds={14}
          marks={MARKS}
          at={at()}
          height={440}
          onTime={(seconds, playing) => setLast(`${seconds.toFixed(1)} s, ${playing ? 'playing' : 'still'}`)}
          onReady={() => setLast('ready')}
        />
        <Row gap={8} wrap>
          {MARKS.map((m) => (
            <Chip testTag={`vd-at-${m.at}`} selected={at() === m.at} onPress={() => setAt(m.at)}>
              {m.label ?? ''}
            </Chip>
          ))}
        </Row>
      </Section>
      <Section title="NO POSTER, NO SOUND, AGAIN AND AGAIN">
        <Video testTag="vd-loop" src={file('short.mp4')} label="Two seconds of it" aspect={PHONE} width={160} loop />
      </Section>
      <Section title="WEBM">
        <Video
          testTag="vd-webm"
          src={file('short.webm')}
          label="The same, as WebM"
          aspect={PHONE}
          width={160}
          onError={failed('webm')}
        />
      </Section>
      <Section title="WHAT CAN’T BE PLAYED">
        <Video
          testTag="vd-missing"
          src={file('missing.png')}
          label="A recording that is gone"
          height={160}
          onError={failed('missing')}
        />
        <Video
          testTag="vd-text"
          src={file('notes.txt')}
          label="Not a recording"
          height={160}
          onError={failed('text')}
        />
      </Section>
    </Sheet>
  )
}

// ── HtmlView ────────────────────────────────────────────────────────────────

/** The page of a report, whole; with `name` in the params another file of ../files (`sealed.html`, `stuck.html`). */
export function ReportPage() {
  const { params } = usePage()
  const name = typeof params.name === 'string' ? params.name : 'report.html'
  const [last, setLast] = createSignal('none')
  return (
    <Page title="Orders lost with a slow warehouse" subtitle="acme/shop #482">
      <HtmlView
        testTag="rp-page"
        weight={1}
        src={file(name)}
        label="Orders lost with a slow warehouse"
        onLink={(href) => setLast(`link ${href}`)}
        onError={(message) => setLast(message)}
        onReady={() => setLast('ready')}
      />
      <Column padding={16}>
        <Text testTag="rp-last" role="code" tone="secondary" maxLines={1}>
          {last()}
        </Text>
      </Column>
    </Page>
  )
}

const SMALL = (title: string, body: string) =>
  `<!DOCTYPE html><meta name="viewport" content="width=device-width"><body style="font:16px system-ui;margin:16px"><h2>${title}</h2>${body}`

export function HtmlPage() {
  const [last, setLast] = createSignal('none')
  const [count, setCount] = createSignal(1)
  const box = (tag: string, html: string, height?: number): JSX.Element => (
    <HtmlView testTag={tag} label={tag} html={html} height={height} onLink={(href) => setLast(`link ${href}`)} />
  )
  return (
    <Sheet title="HtmlView" tag="hv" last={last()}>
      <Section title="FROM THE SCRIPT, WITH ITS LINKS">
        {box(
          'hv-links',
          SMALL(
            'Links',
            '<p><a href="https://acme.test/a?b=1&amp;c=2">Whole</a></p><p><a href="runs/7">Relative</a></p><p><a href="#end">Inside</a></p><p style="margin-top:900px" id="end">The end</p>',
          ),
          200,
        )}
      </Section>
      <Section title="ANOTHER PAGE EACH TIME">
        {box('hv-count', SMALL(`Page ${count()}`, ''), 100)}
        <Button testTag="hv-next" small onPress={() => setCount((n) => n + 1)}>
          Next page
        </Button>
      </Section>
      <Section title="LIGHT OR DARK, AS THE APP">
        {box(
          'hv-scheme',
          SMALL(
            'It follows',
            '<style>@media (prefers-color-scheme: dark) {body {background: #171613; color: #efece4}}</style>',
          ),
          100,
        )}
      </Section>
      <Section title="NOT THERE, NOT SET, NO HEIGHT (400)">
        <HtmlView
          testTag="hv-missing"
          label="A report that is gone"
          src={file('missing.html')}
          height={120}
          onError={setLast}
        />
        <HtmlView testTag="hv-unset" label="Nothing yet" height={60} />
        <HtmlView testTag="hv-tall" label="No height" html={SMALL('No height given', '')} />
      </Section>
      <Section title="A SMALL SCREEN OF THE WAREHOUSE, FOR SCALE">
        <Image src={DELIVERY_SMALL} height={120} />
      </Section>
    </Sheet>
  )
}
