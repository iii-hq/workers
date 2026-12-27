/** A page at its own width, Compare, Blocks, Pin, the files that go out, the hinge, a List of them, and the widgets. */
import {
  type Block,
  Blocks,
  Button,
  Canvas,
  Card,
  Column,
  Compare,
  createList,
  createSignal,
  defineWidget,
  HtmlView,
  type Hue,
  type IiiError,
  Image,
  iii,
  type JSX,
  List,
  ListRow,
  type PageSize,
  type PictureRegion,
  Pin,
  type PinState,
  Row,
  Text,
  useEnv,
  usePage,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import { CHECKOUT, file, NOTES, playingOf } from './acme'
import { Acts, Section, Sheet, short, Whole } from './shared'

// ── HtmlView with page ──────────────────────────────────────────────────────

const DEVICES = [
  { w: 390, h: 844, label: 'Phone' },
  { w: 851, h: 882, label: 'Unfolded' },
  { w: 1440, h: 900, label: 'Computer' },
]

/** One screen alone, at the size of three devices, its width in the person's hand. `path` in the params: another file. */
export function SizePage() {
  const { params } = usePage()
  const path = typeof params.path === 'string' ? params.path : 'addr.html'
  const [page, setPage] = createSignal<PageSize | null>({ w: 390, h: 844, radius: 24 })
  const [last, setLast] = createSignal('none')
  const [size, setSize] = createSignal('no size yet')
  return (
    <Whole
      title="A page at its own width"
      tag="sz"
      last={`${last()} · ${size()}`}
      buttons={
        <Acts
          tag="sz"
          acts={[
            ...DEVICES.map(({ label, w, h }) => {
              return [label.toLowerCase(), label, () => setPage({ w, h, radius: 24 })] as const
            }),
            ['tall', 'No height', () => setPage({ w: 1024 })],
            ['box', 'As the box', () => setPage(null)],
          ]}
        />
      }
    >
      <HtmlView
        testTag="sz-page"
        weight={1}
        label="Checkout, playing"
        src={file(path)}
        cover={file('addr.webp', 'addr')}
        page={page()}
        resize={{ min: 320, max: 1600, stops: DEVICES }}
        fold={page()?.w === 851}
        onReady={() => setLast('ready')}
        onLink={(href) => setLast(`link ${href}`)}
        onError={(message) => setLast(`error ${message}`)}
        onEnd={(w, h) => setLast(`end ${w} ${h}`)}
        onFrame={(w, h, scale) => setSize(`${w} × ${h} at ${short(scale)}`)}
      />
    </Whole>
  )
}

/** Small ones: a phone and a computer in a low box, square corners, no handles, a cover that fails, a page that does. */
export function SizesPage() {
  const [last, setLast] = createSignal('none')
  const box = (tag: string, page: PageSize, more: Partial<Parameters<typeof HtmlView>[0]> = {}): JSX.Element => (
    <HtmlView
      testTag={tag}
      label={tag}
      src={file('pay.html')}
      height={320}
      page={page}
      onFrame={(w, h, scale) => setLast(`${tag} ${w} × ${h} at ${short(scale)}`)}
      onError={(message) => setLast(`${tag} ${message}`)}
      {...more}
    />
  )
  return (
    <Sheet title="Pages in small boxes" tag="ss" last={last()}>
      <Section title="A PHONE, WHOLE IN A LOW BOX">{box('ss-phone', { w: 390, h: 844, radius: 40 })}</Section>
      <Section title="A COMPUTER, IN THE SAME">{box('ss-wide', { w: 1440, h: 900 })}</Section>
      <Section title="NARROWER THAN A PAGE MAY BE: 240">{box('ss-least', { w: 100, h: 400 })}</Section>
      <Section title="A COVER, WHILE ITS PAGE NEVER COMES">
        {box('ss-cover', { w: 390, h: 844 }, { src: file('never.html'), cover: file('pay.webp', 'pay') })}
      </Section>
      <Section title="A COVER THAT FAILS, AND A PAGE THAT DOES">
        {box('ss-missing', { w: 390, h: 844 }, { src: file('missing.html'), cover: file('missing.webp') })}
      </Section>
    </Sheet>
  )
}

// ── Compare ─────────────────────────────────────────────────────────────────

const ADDRESS = { before: file('addr-before.webp', 'addr-before'), after: file('addr.webp', 'addr') }
const PAYMENT = { before: file('pay-before.webp', 'pay-before'), after: file('pay.webp', 'pay') }

/** Where Payment has its ways to pay, in fractions of it. */
const PAYS: PictureRegion = [0, 0.2, 1, 0.3]

/** The three ways to compare, a part of both, two shapes, a frame that is low, and pictures that don't come. */
export function ComparePage() {
  const [at, setAt] = createSignal(0.5)
  const [part, setPart] = createSignal<PictureRegion | null>(PAYS)
  return (
    <Sheet title="Compare" tag="cp" last={`line at ${short(at())}`}>
      <Section title="WIPE">
        <Row gap={8} wrap>
          <Acts
            tag="cp"
            acts={[
              ['start', 'Before', () => setAt(1)],
              ['middle', 'Half', () => setAt(0.5)],
              ['end', 'After', () => setAt(0)],
            ]}
          />
        </Row>
        <Compare
          testTag="cp-wipe"
          label="Address"
          {...ADDRESS}
          beforeLabel="Before, round 3"
          afterLabel="Now"
          at={at()}
          height={420}
          radius={12}
          pins={[
            { x: 0.5, y: 0.3, n: 1, state: 'done' },
            { x: 0.7, y: 0.6, n: 2, state: 'done', side: 'after' },
          ]}
        />
      </Section>
      <Section title="SIDE">
        <Compare
          testTag="cp-side"
          label="Payment"
          {...PAYMENT}
          beforeLabel="Before, round 3"
          afterLabel="Now"
          mode="side"
          height={420}
          radius={12}
          pins={[{ x: 0.7, y: 0.3, n: 2, state: 'done' }]}
        />
      </Section>
      <Section title="HOLD: THE BEFORE WHILE IT IS PRESSED">
        <Compare testTag="cp-hold" label="Payment" {...PAYMENT} beforeLabel="Before" mode="hold" height={300} />
      </Section>
      <Section title="COVER: THE TOP OF A PHONE IN A LOW FRAME">
        <Compare testTag="cp-cover" label="Address" {...ADDRESS} fit="cover" height={160} radius={8} />
      </Section>
      <Section title="A PART OF BOTH: THE FRAME HAS ITS SHAPE">
        <Row gap={8} wrap>
          <Acts
            tag="cp"
            acts={[
              ['whole', 'All of it', () => setPart(null)],
              ['part', 'The ways to pay', () => setPart(PAYS)],
              ['near', 'Nearer', () => setPart([0.4, 0.2, 0.6, 0.15])],
            ]}
          />
        </Row>
        <Compare
          testTag="cp-region"
          label="Payment, the ways to pay"
          {...PAYMENT}
          beforeLabel="Before, round 3"
          afterLabel="Now"
          region={part()}
          height={320}
          radius={12}
          pins={[{ x: 0.7, y: 0.3, n: 2, state: 'done' }]}
        />
      </Section>
      <Section title="TWO SHAPES: THE FRAME IS THE AFTER’S">
        <Compare
          testTag="cp-shapes"
          label="Phone and computer"
          before={file('addr.webp', 'addr')}
          after={file('wide.webp', 'wide')}
        />
      </Section>
      <Section title="NO BEFORE, ONE THAT IS GONE, ONE ON ITS WAY">
        <Row gap={12}>
          <Compare testTag="cp-only" label="Only now" after={ADDRESS.after} weight={1} height={180} />
          <Compare
            testTag="cp-gone"
            label="The before is gone"
            before={file('missing.webp')}
            after={ADDRESS.after}
            weight={1}
            height={180}
          />
          <Compare
            testTag="cp-never"
            label="The after is on its way"
            before={ADDRESS.before}
            after={file('never.webp')}
            aspect={390 / 844}
            weight={1}
            height={180}
          />
        </Row>
      </Section>
    </Sheet>
  )
}

/** The whole page a Compare that lies over the hinge of an open book: `env.posture` book, `env.hinge` in the middle. */
export function BookPage() {
  const env = useEnv()
  const hinge = () => {
    const { posture, hinge: at } = env
    return at ? `${posture}, hinge at ${short(at.at, at.size)}` : `${posture}, no hinge`
  }
  return (
    <Whole title="An open book" tag="bk" last={hinge()}>
      <Compare
        testTag="bk-compare"
        weight={1}
        label="Payment"
        {...PAYMENT}
        beforeLabel="Before, round 3"
        afterLabel="Now, round 4"
        fold
        radius={12}
        pins={[
          { x: 0.7, y: 0.3, n: 2, state: 'done' },
          { x: 0.5, y: 0.93, n: 3, state: 'done', side: 'after' },
        ]}
      />
    </Whole>
  )
}

// ── Blocks and Pin ──────────────────────────────────────────────────────────

const ROUND: Block[] = [{}, {}, { w: 2 }, { state: 'doing', w: 2 }, { state: 'todo' }, { state: 'todo' }]
const PAST: Block[] = [{ state: 'past' }, { state: 'past' }, { state: 'past', w: 2 }, {}, { state: 'todo' }]
const HUES: Hue[] = ['blue', 'purple', 'teal', 'green', 'amber', 'rose']

export function BlocksPage() {
  const [drawn, setDrawn] = createSignal(2)
  const step = () => setDrawn((n) => (n + 1) % 7)
  const items = (): Block[] =>
    Array.from({ length: 6 }, (_, i) => ({ state: i < drawn() ? 'done' : i === drawn() ? 'doing' : 'todo' }))
  return (
    <Sheet title="Blocks" tag="bl" last={`${drawn()} of 6`}>
      <Section title="TILE: PHONES, A FOLD, A COMPUTER">
        <Blocks testTag="bl-tile" label="3 of 6 screens are drawn" size="tile" items={ROUND} />
      </Section>
      <Section title="LINE">
        <Blocks testTag="bl-line" label="3 of 6 screens are drawn" items={ROUND} />
        <Blocks testTag="bl-past" label="A round before this one" items={PAST} />
      </Section>
      <Section title="AS IT GOES">
        <Button testTag="bl-next" small onPress={step}>
          Next
        </Button>
        <Blocks testTag="bl-steps" label={`${drawn()} of 6 screens are drawn`} size="tile" items={items()} />
      </Section>
      <Section title="IN A HUE">
        <Blocks
          testTag="bl-hues"
          label="Six of them, a hue each"
          items={HUES.flatMap((hue) => [{ hue }, { hue, state: 'doing' }, { hue, state: 'todo' }] as Block[])}
        />
      </Section>
      <Section title="A HEIGHT, A WIDTH">
        <Blocks testTag="bl-low" label="Lower tiles" size="tile" height={32} items={ROUND} />
        <Blocks testTag="bl-wide" label="Tiles that share a width" size="tile" height={40} width={-1} items={ROUND} />
      </Section>
      <Section title="MORE THAN FIT, MORE THAN 64, NONE">
        <Blocks
          testTag="bl-narrow"
          label="30 screens in a narrow place"
          width={120}
          items={Array.from({ length: 30 }, () => ({}))}
        />
        <Blocks testTag="bl-many" label="80 screens" items={Array.from({ length: 80 }, () => ({}))} />
        <Blocks testTag="bl-none" label="No screens" items={[]} />
      </Section>
    </Sheet>
  )
}

const PIN_STATES: PinState[] = ['draft', 'waiting', 'doing', 'done']

export function PinPage() {
  return (
    <Sheet title="Pin">
      <Section title="IN EVERY STATE">
        <Row gap={12} align="center">
          {PIN_STATES.map((state, i) => (
            <Pin testTag={`pi-${state}`} n={i + 1} state={state} />
          ))}
          <Pin testTag="pi-none" />
          <Pin testTag="pi-hundred" n={999} />
          <Pin testTag="pi-too-many" n={1000} />
        </Row>
      </Section>
      <Section title="IN A HUE">
        <Row gap={12} align="center">
          {HUES.map((hue, i) => (
            <Pin n={i + 1} hue={hue} state={PIN_STATES[i % 4]} />
          ))}
        </Row>
      </Section>
      <Section title="BESIDE THE WORDS OF A NOTE">
        {NOTES.map(({ id, n, state, words }) => (
          <ListRow testTag={`pi-${id}`} title={words} subtitle={state} leading={<Pin n={n} state={state} />} />
        ))}
      </Section>
    </Sheet>
  )
}

/** The pieces in the rows of a List, with bound values; a Canvas and a page are only their label there. */
export function FeedPage() {
  const rows = createList({
    key: 'id',
    items: Array.from({ length: 30 }, (_, i) => ({
      id: `r${i}`,
      words: NOTES[i % NOTES.length]?.words ?? '',
      n: i + 1,
      of: `${i % 7} of 6 screens`,
      items: Array.from(
        { length: 6 },
        (_, j) => ({ state: j < i % 7 ? 'done' : j === i % 7 ? 'doing' : 'todo' }) as Block,
      ),
      after: file(i % 2 ? 'pay.webp' : 'addr.webp', i % 2 ? 'pay' : 'addr'),
    })),
  })
  return (
    <Whole title="Pieces in a List" tag="fd" last="30 rows">
      <List
        testTag="fd-list"
        weight={1}
        source={rows}
        templates={[
          (row) => (
            <Column gap={8} padding={[12, 16]}>
              <ListRow
                title={row.words}
                leading={<Pin testTag="fd-pin" n={row.n} state="doing" />}
                trailing={<Blocks testTag="fd-blocks" label={row.of} items={row.items} width={80} />}
              />
              <Row gap={8}>
                <Compare testTag="fd-compare" label={row.words} after={row.after} width={60} height={100} fit="cover" />
                <Canvas testTag="fd-canvas" label={row.words} boards={CHECKOUT} height={40} />
              </Row>
            </Column>
          ),
        ]}
      />
    </Whole>
  )
}

// ── Files that go out ───────────────────────────────────────────────────────

/** The clipboard, the share sheet and Downloads, with a file the host fetches; and what they refuse. */
export function OutPage() {
  const [last, setLast] = createSignal('none')
  const said = (what: string, asked: Promise<unknown>) =>
    void asked.then(
      () => setLast(`${what} ok`),
      (err: IiiError) => setLast(`${what} ${err.code}`),
    )
  const button = (id: string, text: string, ask: () => Promise<unknown>) => (
    <Button testTag={`ot-${id}`} kind="outline" onPress={() => said(id, ask())}>
      {text}
    </Button>
  )
  const image = file('pay.webp', 'pay')
  return (
    <Sheet title="Files that go out" tag="ot" last={last()}>
      <Section title="THE CLIPBOARD">
        {button('image', 'Copy the picture', () => iii.clipboard.writeFile(image, 'image'))}
        {button('html', 'Copy the page’s HTML', () => iii.clipboard.writeFile(file('pay.html'), 'text'))}
        {button('drawn', 'Draw it, then copy it', () =>
          iii.call('catalog7::draw', {}, { timeoutMs: 60_000 }).then(() => iii.clipboard.writeFile(image, 'image')),
        )}
        {button('twice', 'Copy two: the second wins', () => {
          void iii.clipboard.writeFile(image, 'image').catch(() => {})
          return iii.clipboard.writeFile(file('pay.html'), 'text')
        })}
      </Section>
      <Section title="ANOTHER APP, DOWNLOADS">
        {button('share', 'Share the picture', () => iii.share({ file: image, filename: 'Payment.webp' }))}
        {button('save', 'Save the page', () => iii.saveFile({ file: file('pay.html'), filename: 'Payment.html' }))}
      </Section>
      <Section title="WHAT CAN’T GO">
        {button('missing', 'One that is gone', () => iii.clipboard.writeFile(file('missing.webp'), 'image'))}
        {button('big', 'One too big', () => iii.clipboard.writeFile(file('too-big.webp'), 'image'))}
        {button('torn', 'One that is torn', () => iii.clipboard.writeFile(file('torn.webp'), 'image'))}
        {button('kind', 'A page as a picture', () => iii.clipboard.writeFile(file('pay.html'), 'image'))}
        {button('never', 'One that never comes', () => iii.share({ file: file('never.webp'), filename: 'Never.webp' }))}
      </Section>
    </Sheet>
  )
}

// ── Widgets ─────────────────────────────────────────────────────────────────

/** A round as it goes: tiles in M, a line in S. */
export const roundWidget = defineWidget({
  title: 'A round',
  icon: 'layers',
  blurb: 'The screens an agent is drawing now',
  sizes: ['S', 'M'],
  view: () => {
    const w = useWidget()
    return (
      <Widget title="Courier map" open="checkout">
        <Column gap={12} height={-1} justify="spaceBetween">
          <Text testTag="wr-says" role="heading" maxLines={2}>
            Drawing the 4th of 6
          </Text>
          <Blocks
            testTag="wr-blocks"
            label="3 of 6 screens are drawn"
            size={w.size() === 'S' ? 'line' : 'tile'}
            items={ROUND}
          />
        </Column>
      </Widget>
    )
  },
})

/** The last screens of a drawing, with a way in; a Canvas and a Compare as a widget has them. */
export const canvasWidget = defineWidget({
  title: 'A canvas',
  icon: 'layout-grid',
  blurb: 'Two screens of a drawing, and its notes',
  sizes: ['M', 'L'],
  view: () => {
    const [last, setLast] = createSignal('2 notes, not sent')
    return (
      <Widget title="Checkout, one page">
        <Column gap={8} height={-1}>
          <Row gap={10} weight={1} justify="center">
            <Compare testTag="wc-compare" label="Payment" {...PAYMENT} height={-1} radius={8} width={100} />
            <Image
              testTag="wc-image"
              file={file('addr.webp', 'addr')}
              height={-1}
              width={100}
              radius={8}
              fit="cover"
              anchor="top"
            />
            <Canvas
              testTag="wc-canvas"
              label="Checkout, 8 screens"
              boards={CHECKOUT}
              weight={1}
              playing={playingOf('cart')}
            />
          </Row>
          <Row gap={8} align="center">
            <Pin n={2} state="waiting" />
            <Text testTag="wc-last" weight={1} role="small" tone="secondary" maxLines={1}>
              {last()}
            </Text>
            <Button
              testTag="wc-copy"
              small
              kind="outline"
              onPress={() =>
                void iii.clipboard.writeFile(PAYMENT.after, 'image').then(
                  () => setLast('Copied'),
                  (err: IiiError) => setLast(err.code),
                )
              }
            >
              Copy
            </Button>
            <Button testTag="wc-open" small onPress={() => void iii.nav.push('checkout')}>
              Open
            </Button>
          </Row>
        </Column>
      </Widget>
    )
  },
})

/** The pieces in a Card, as a List of canvases has them. */
export function CardsPage() {
  const [open, setOpen] = createSignal('none')
  return (
    <Sheet title="A list of canvases" tag="cd" last={open()}>
      {['Checkout, one page', 'Courier map'].map((name, i) => (
        <Card testTag={`cd-${i}`} gap={8} onPress={() => setOpen(name)}>
          <Text role="heading">{name}</Text>
          <Blocks label="A round" items={i ? ROUND : PAST} />
          <Text role="small" tone="secondary">
            {i ? 'Drawing now' : '2 notes to send'}
          </Text>
        </Card>
      ))}
    </Sheet>
  )
}
