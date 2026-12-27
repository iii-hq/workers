/** Catalogue 7's edges: what the SDK and the test host do around a Canvas, a page at its own width, files that go out and the hinge. */
import {
  Blocks,
  type Board,
  Button,
  Canvas,
  type CanvasMode,
  type CanvasPlaying,
  type CanvasView,
  Column,
  Compare,
  createList,
  createSignal,
  defineApp,
  defineWidget,
  type HostFile,
  HtmlView,
  IconButton,
  type IiiError,
  iii,
  List,
  ListRow,
  Page,
  type PageSize,
  Pin,
  Show,
  Text,
  Widget,
} from '../../src/index'

const [log, setLog] = createSignal<string[]>([])
const add = (...what: unknown[]) => setLog((l) => [...l, what.join(' ')])
const said = (what: string) => [() => add(what), (err: IiiError) => add(what, err.code)] as const

const file = (path: string, key?: string): HostFile => ({
  fn: 'demo::file',
  payload: { path },
  ...(key ? { key } : {}),
})
const PICTURE = file('cart.png', 'k1')
const PAGE = file('cart.html', 'k2')

const phone = (id: string, x: number, more: Partial<Board> = {}): Board => ({
  id,
  x,
  y: 0,
  w: 390,
  h: 844,
  title: id,
  files: [{ w: 780, ...file(`${id}.webp`, id) }],
  ...more,
})
/** `lost` can't be placed, `over` lies on the right half of `pay`. */
const BOARDS: Board[] = [
  phone('cart', 0),
  phone('addr', 470),
  phone('pay', 940, { playable: true }),
  phone('over', 1135, { title: undefined }),
  phone('next', 0, { y: 1000, state: 'planned' }),
  phone('lost', Number.NaN),
]

function Root() {
  const [boards, setBoards] = createSignal(BOARDS)
  const [selected, setSelected] = createSignal<string | string[] | null>(null)
  const [playing, setPlaying] = createSignal<CanvasPlaying | null>(null)
  const [mode, setMode] = createSignal<CanvasMode>('browse')
  const [bar, setBar] = createSignal(true)
  iii.on('demo::on-step', {}, (step) => {
    switch (step) {
      case 'several':
        return setSelected(['cart', 'addr'])
      case 'none':
        return setSelected(null)
      case 'without-pay':
        return setBoards(BOARDS.filter((b) => b.id !== 'pay'))
      case 'play':
        return setPlaying({ board: 'pay', src: PAGE })
      case 'stop':
        return setPlaying(null)
      case 'still':
      case 'point':
        return setMode(step)
      case 'no-bar':
        return setBar(false)
    }
  })
  return (
    <Page title="Checkout">
      <Column>
        <Canvas
          testTag="canvas"
          label="Checkout, 5 screens"
          weight={1}
          boards={boards()}
          labels={[{ id: 'phones', x: 0, y: 0, text: 'Phones' }]}
          pins={[
            { id: 'n1', board: 'cart', x: 0.5, y: 0.5, n: 1, state: 'waiting' },
            { id: 'n2', board: 'pay', x: 0.2, y: 0.5, n: 2 },
          ]}
          selected={selected()}
          playing={playing()}
          mode={mode()}
          bar={
            <Show when={bar()}>
              <IconButton testTag="play" icon="play" label="Play" onPress={() => add('play')} />
            </Show>
          }
          onPress={(board, x, y) => {
            add('press', board, x, y)
            setSelected(board)
          }}
          onLongPress={(board, x, y) => add('long', board, x, y)}
          onSelect={(id) => {
            add('select', id)
            setSelected(id)
          }}
          onPlay={(board) => add('play', board)}
          onOpen={(pin) => add('open', pin)}
          onRegion={(...region) => add('region', ...region)}
          onLink={(href) => add('link', href)}
          onDismiss={() => add('dismiss')}
          onReady={() => add('ready')}
          onError={(message) => add('error', message)}
        />
        <Text testTag="log">{log().join(', ')}</Text>
      </Column>
    </Page>
  )
}

/** Where a Canvas and a page are asked to be, by what holds the place. */
function Places() {
  const [view, setView] = createSignal<CanvasView | null>()
  const [page, setPage] = createSignal<PageSize>({ w: 390, h: 844 })
  const [data, setData] = createSignal({ view: { boards: ['cart'] }, page: { w: 390 }, seen: 0 })
  iii.on<string>('demo::on-place', {}, (step) => {
    if (step === 'all') setView({ all: true })
    if (step === 'closer') setView({ by: 1.35 })
    if (step === 'nowhere') setView(null)
    if (step === 'phone') setPage({ w: 390, h: 844 })
    if (step === 'poll') setData((d) => ({ ...structured(d), seen: d.seen + 1 }))
    if (step === 'other') setData((d) => ({ ...d, view: { boards: ['addr'] }, page: { w: 820 } }))
  })
  return (
    <Column>
      <Canvas testTag="held" label="held" boards={BOARDS} view={view()} />
      <Canvas testTag="made" label="made" boards={BOARDS} view={{ boards: data().view.boards, pad: 8 }} />
      <Canvas testTag="picked" label="picked" boards={BOARDS} view={data().view} />
      <Canvas testTag="literal" label="literal" boards={BOARDS} view={{ all: true }} onRegion={() => {}} />
      <HtmlView
        testTag="page"
        label="page"
        src={PAGE}
        page={page()}
        resize={{
          min: 320,
          max: 1440,
          stops: [
            { w: 390, h: 844, label: 'Phone' },
            { w: 1440, h: 900, label: 'Computer' },
          ],
        }}
        onFrame={(w, h, scale) => add('frame', w, h, scale)}
        onEnd={(w, h) => {
          add('end', w, h)
          void iii.mic.start().then(...said('mic'))
        }}
      />
      <HtmlView testTag="wide" label="wide" src={PAGE} page={{ w: data().page.w }} onFrame={() => {}} />
      <HtmlView testTag="plain" label="plain" src={PAGE} onFrame={() => {}} onEnd={() => {}} />
      <Text testTag="log">{log().join(', ')}</Text>
    </Column>
  )
}
const structured = <T,>(v: T): T => JSON.parse(JSON.stringify(v)) as T

/** What goes to the clipboard, to another app, to Downloads. */
function Out() {
  const button = (tag: string, act: () => Promise<unknown>) => (
    <Button testTag={tag} text={tag} onPress={() => void act().then(...said(tag))} />
  )
  return (
    <Column>
      {button('image', () => iii.clipboard.writeFile(PICTURE, 'image'))}
      {button('text', () => iii.clipboard.writeFile(PAGE, 'text'))}
      {button('html-as-image', () => iii.clipboard.writeFile(PAGE, 'image'))}
      {button('later', () =>
        iii.call('demo::draw', {}, { timeoutMs: 120_000 }).then(() => iii.clipboard.writeFile(PICTURE, 'image')),
      )}
      {button('elsewhere', () => {
        void iii.nav.push('hinge')
        return iii.clipboard.writeFile(PICTURE, 'image')
      })}
      {button('after-mic', () => iii.mic.start().then(() => iii.clipboard.writeFile(PICTURE, 'image')))}
      {button('share-and-go', () => {
        const shared = iii.share({ file: PICTURE, filename: 'cart.png' })
        void iii.nav.push('hinge')
        return shared
      })}
      {button('twice', () => {
        void iii.clipboard.writeFile(PICTURE, 'image').then(...said('first'))
        return iii.clipboard.writeFile(PAGE, 'text')
      })}
      {button('words', () => iii.clipboard.writeText('28 orders'))}
      {button('as-pdf', () => iii.clipboard.writeFile(PICTURE, 'pdf' as 'image'))}
      {button('no-file', () => iii.clipboard.writeFile({} as HostFile, 'image'))}
      {button('foreign', () => iii.clipboard.writeFile({ fn: 'kanban::file' }, 'image'))}
      {button('missing', () => iii.clipboard.writeFile(file('gone.png'), 'image'))}
      {button('huge', () => iii.clipboard.writeFile(file('huge.png'), 'image'))}
      {button('share', () => iii.share({ file: PICTURE, filename: 'cart.png' }))}
      {button('share-foreign', () => iii.share({ file: { fn: 'kanban::file' }, filename: 'cart.png' }))}
      {button('save', () =>
        iii.saveFile({ file: PAGE, filename: 'cart.html', mime: 'text/html' }).then(({ path }) => add(path)),
      )}
      {button('save-gone', () => iii.saveFile({ file: file('gone.png'), filename: 'gone.png' }))}
      {button('drawn-share', () =>
        iii
          .call('demo::draw', {}, { timeoutMs: 120_000 })
          .then(() => iii.share({ file: PICTURE, filename: 'cart.png' })),
      )}
      {button('drawn-save', () =>
        iii.call('demo::draw', {}, { timeoutMs: 120_000 }).then(() => iii.saveFile({ file: PAGE, filename: 'a.html' })),
      )}
      {button('drawn-bytes', () =>
        iii
          .call('demo::draw', {}, { timeoutMs: 120_000 })
          .then(() => iii.saveFile({ data: 'aGk=', mime: 'text/plain', filename: 'hi.txt' })),
      )}
      {button('share-nothing', () => iii.share({} as { text: string }))}
      {button('share-void', () => iii.share(undefined as unknown as { text: string }))}
      {button('save-nothing', () =>
        iii.saveFile({ filename: 'cart.png' } as { data: string; mime: string; filename: string }),
      )}
      {button('share-empty', () => iii.share({ text: '' }))}
      {button('save-empty', () => iii.saveFile({ data: '', mime: 'text/plain', filename: 'empty.txt' }))}
      {button('bytes', () => iii.share({ data: 'aGk=', mime: 'text/plain', filename: 'hi.txt' }))}
      <Text testTag="log">{log().join(', ')}</Text>
    </Column>
  )
}

/** What the host answers to a request the SDK would refuse. */
function Raw() {
  const { __iiiui_request: request } = globalThis as unknown as {
    __iiiui_request: (method: number, args: object) => Promise<unknown>
  }
  iii.on<{ method: number; args: object }>('demo::on-raw', {}, ({ method, args }) => {
    void request(method, args).then(
      () => add('ok'),
      (err: IiiError) => add(err.code),
    )
  })
  return (
    <Column>
      <Button testTag="touch" text="Touch" onPress={() => {}} />
      <Button testTag="talk" text="Talk" onHold={() => {}} />
      <Text testTag="log">{log().join(', ')}</Text>
    </Column>
  )
}

/** The pieces with no event, and where only a label is drawn. */
function Pieces() {
  const rows = createList({ key: 'id', items: [{ id: 'r1', n: 2, items: [{ state: 'doing' as const }] }] })
  return (
    <Column>
      <Compare
        testTag="compare"
        label="Payment"
        before={file('pay-3.webp')}
        after={file('pay-4.webp')}
        mode="side"
        at={0.4}
        pins={[{ x: 0.5, y: 0.8, n: 1, state: 'done', side: 'after' }]}
      />
      <Blocks testTag="blocks" label="1 of 2 is drawn" size="tile" items={[{}, { state: 'todo', w: 2, hue: 'teal' }]} />
      <List
        testTag="list"
        source={rows}
        templates={[
          (row) => (
            <ListRow
              title={row.id}
              leading={<Pin n={row.n} state="doing" hue="blue" />}
              trailing={<Blocks label="1 of 1" items={row.items} />}
            />
          ),
        ]}
      />
      <List
        testTag="surfaces"
        source={rows}
        templates={[(row) => <Canvas label={row.id} boards={BOARDS} onPress={() => add('in a row')} />]}
      />
    </Column>
  )
}

function Hinge() {
  iii.onEnv((env, changed) => add(...changed, env.hinge ? `${env.hinge.at}+${env.hinge.size}` : 'flat'))
  return (
    <Column>
      <Text testTag="hinge">{iii.env.hinge ? `${iii.env.hinge.at} ${iii.env.hinge.size}` : 'none'}</Text>
      <Text testTag="log">{log().join(', ')}</Text>
    </Column>
  )
}

const board = defineWidget({
  title: 'Checkout',
  icon: 'layers',
  sizes: ['M'],
  view: () => (
    <Widget title="Checkout">
      <Canvas testTag="small" label="Checkout" boards={BOARDS} onPress={() => add('in a widget')} />
      <Button
        testTag="widget-copy"
        text="Copy"
        onPress={() => void iii.clipboard.writeFile(PICTURE, 'image').then(...said('widget copy'))}
      />
      <Button
        testTag="widget-share"
        text="Share"
        onPress={() => void iii.share({ file: PICTURE, filename: 'cart.png' }).then(...said('widget share'))}
      />
      <Button
        testTag="widget-save"
        text="Save"
        onPress={() => void iii.saveFile({ file: PICTURE, filename: 'cart.png' }).then(...said('widget save'))}
      />
      <Text testTag="widget-log">{log().join(', ')}</Text>
    </Widget>
  ),
})

defineApp({
  catalog: 7,
  pages: { root: Root, places: Places, out: Out, pieces: Pieces, hinge: Hinge, raw: Raw },
  widgets: { board },
})
