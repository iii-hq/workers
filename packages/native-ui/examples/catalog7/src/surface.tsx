/** Canvas (catalogue 7): the surface as a worker's page has it, then its rules one at a time. */
import {
  type Board,
  Canvas,
  type CanvasCursor,
  type CanvasInset,
  type CanvasMode,
  type CanvasPin,
  type CanvasPlaying,
  type CanvasView,
  Column,
  createMemo,
  createSignal,
  IconButton,
  Page,
  Scroll,
  Show,
  Text,
  usePage,
} from '@iii-dev/native-ui'
import { CHECKOUT, file, NOTES, PLAYS, picture, playingOf, SECTIONS, screen, screenOf, table } from './acme'
import { Acts, Last, Section, short, Whole } from './shared'

const place = (board: string | null, x: number, y: number) => `${board ?? 'nothing'} ${short(x, y)}`
const described = (region: [number, number, number, number, number]) => `region ${short(...region)}`

/** The drawing of the checkout: select, point, play and go, everything a page of the worker does with one Canvas. */
export function CheckoutPage() {
  const [selected, setSelected] = createSignal<string | null>(null)
  const [mode, setMode] = createSignal<CanvasMode>('browse')
  const [view, setView] = createSignal<CanvasView>({ all: true })
  const [playing, setPlaying] = createSignal<CanvasPlaying | null>(null)
  const [added, setAdded] = createSignal<CanvasPin[]>([])
  const [last, setLast] = createSignal('none')
  const [at, setAt] = createSignal('nowhere yet')
  const pins = createMemo<CanvasPin[]>(() => [...NOTES.map(({ words: _, ...pin }) => pin), ...added()])

  const stop = () => setPlaying(null)
  const play = (board: string) => {
    if (!PLAYS.includes(board)) return
    setSelected(board)
    setPlaying(playingOf(board))
  }
  const press = (board: string | null, x: number, y: number) => {
    setLast(`press ${place(board, x, y)}`)
    if (playing()) return void stop()
    if (mode() === 'point' && board) {
      setAdded((list) => [...list, { id: `a${list.length + 1}`, board, x, y, n: NOTES.length + list.length + 1 }])
      setMode('browse')
    }
    setSelected(board)
  }
  const follow = (href: string) => {
    setLast(`link ${href}`)
    const board = screenOf(href)
    if (!board) return
    stop()
    setSelected(board)
    setView({ boards: [board] })
  }

  return (
    <Whole
      title="Checkout, one page"
      tag="cv"
      last={`${last()} · ${at()}`}
      buttons={
        <Acts
          tag="cv"
          acts={[
            ['all', 'All', () => setView({ all: true })],
            ['closer', 'Closer', () => setView({ by: 1.35 })],
            ['further', 'Further', () => setView({ by: 1 / 1.35 })],
            ['late', 'The slow ones', () => setView({ boards: ['slow', 'kept'] })],
            ['point', 'Point', () => setMode((m) => (m === 'point' ? 'browse' : 'point'))],
            ['stop', 'Stop', stop],
          ]}
        />
      }
    >
      <Canvas
        testTag="cv-canvas"
        weight={1}
        label="Checkout, 8 screens"
        boards={CHECKOUT}
        labels={SECTIONS}
        pins={pins()}
        selected={selected()}
        mode={mode()}
        view={view()}
        playing={playing()}
        bar={
          <>
            <Show when={PLAYS.includes(selected() ?? '')}>
              <IconButton testTag="cv-play" icon="play" label="Play" onPress={() => play(selected() ?? '')} />
            </Show>
            <IconButton testTag="cv-note" icon="message-square-plus" label="Note" onPress={() => setMode('point')} />
            <IconButton
              testTag="cv-near"
              icon="maximize"
              label="Near"
              onPress={() => setView({ boards: [selected() ?? ''] })}
            />
          </>
        }
        onPress={press}
        onLongPress={(board, x, y) => setLast(`longPress ${place(board, x, y)}`)}
        onSelect={(id) => {
          setLast(`select ${id}`)
          setSelected(id)
        }}
        onOpen={(pin) => setLast(`open ${pin}`)}
        onPlay={(board) => {
          setLast(`play ${board}`)
          play(board)
        }}
        onRegion={(...region) => setAt(described(region))}
        onReady={() => setLast('ready')}
        onLink={follow}
        onError={(message) => setLast(`error ${message}`)}
        onDismiss={() => {
          setLast('dismiss')
          setMode('browse')
          stop()
        }}
      />
    </Whole>
  )
}

/** Two hundred boards, their names under groups of eight: what is out of view is neither drawn nor fetched. */
export function TablePage() {
  const { boards, labels } = table()
  const [selected, setSelected] = createSignal<string[]>([])
  const [view, setView] = createSignal<CanvasView>({ all: true })
  const [last, setLast] = createSignal('none')
  const group = (id: string) => {
    const name = id.split('-')[0]
    return boards.filter((b) => b.id.startsWith(`${name}-`)).map((b) => b.id)
  }
  const choose = (id: string | null) => {
    setLast(`${id}`)
    setSelected(id ? group(id) : [])
  }
  return (
    <Whole
      title="Two hundred screens"
      tag="tb"
      last={last()}
      buttons={
        <Acts
          tag="tb"
          acts={[
            ['all', 'All', () => setView({ all: true })],
            ['first', 'The first', () => setView({ boards: group('g0') })],
            ['final', 'The last', () => setView({ boards: group('g24') })],
          ]}
        />
      }
    >
      <Canvas
        testTag="tb-canvas"
        weight={1}
        label="25 canvases, 200 screens"
        boards={boards}
        labels={labels}
        selected={selected()}
        view={view()}
        onPress={(board) => choose(board)}
        onSelect={choose}
        onRegion={(...region) => setLast(described(region))}
      />
    </Whole>
  )
}

/** `view`, each of its forms, with and without a panel over the surface. */
export function ViewPage() {
  const [view, setView] = createSignal<CanvasView | null>({ all: true })
  const [inset, setInset] = createSignal<CanvasInset>()
  const [last, setLast] = createSignal('nowhere yet')
  return (
    <Whole
      title="Canvas, view"
      tag="vw"
      last={last()}
      buttons={
        <Acts
          tag="vw"
          acts={[
            ['all', 'All', () => setView({ all: true })],
            ['all-tight', 'All, no pad', () => setView({ all: true, pad: 0 })],
            ['one', 'Payment', () => setView({ boards: ['pay'] })],
            ['two', 'Two', () => setView({ boards: ['slow', 'kept'], pad: 40 })],
            ['gone', 'One that is not there', () => setView({ boards: ['gone'] })],
            ['part', 'A part', () => setView({ x: 900, y: 200, w: 480, h: 360, pad: 0 })],
            ['far', 'Far away', () => setView({ x: 20000, y: 0, w: 1000, h: 700 })],
            ['larger', 'Larger', () => setView({ by: 1.35 })],
            ['smaller', 'Smaller', () => setView({ by: 1 / 1.35 })],
            ['none', 'Null', () => setView(null)],
            ['inset', 'A strip', () => setInset((i) => (i ? undefined : { bottom: 132, end: 40 }))],
          ]}
        />
      }
    >
      <Canvas
        testTag="vw-canvas"
        weight={1}
        label="Checkout, 8 screens"
        boards={CHECKOUT}
        labels={SECTIONS}
        view={view()}
        inset={inset()}
        onRegion={(...region) => setLast(described(region))}
      />
    </Whole>
  )
}

const STATES: Board[] = [
  { ...screen('cart', 0, 0), title: 'Ready' },
  { ...screen('addr', 470, 0, { state: 'planned' }), title: 'Planned' },
  { ...screen('pay', 940, 0, { state: 'drawing' }), title: 'Drawing over its picture' },
  { ...screen('done', 1410, 0, { state: 'drawing', files: undefined }), title: 'Drawing' },
  { ...screen('slow', 1880, 0, { dim: true }), title: 'Dim', playable: true },
  { ...screen('kept', 2350, 0, { files: undefined }), title: 'No picture' },
  { id: 'missing', x: 0, y: 1060, w: 390, h: 844, title: 'Gone', files: [{ w: 390, ...file('missing.webp') }] },
  { id: 'never', x: 470, y: 1060, w: 390, h: 844, title: 'On its way', files: [{ w: 390, ...file('never.webp') }] },
  { id: 'big', x: 940, y: 1060, w: 390, h: 844, title: 'Too big', files: [{ w: 390, ...file('too-big.webp') }] },
  { id: 'round', x: 1410, y: 1060, w: 390, h: 390, title: 'Round', radius: 195, files: picture('pay', 585) },
  { id: 'square', x: 1880, y: 1060, w: 390, h: 390, title: 'Square', radius: 0, files: picture('pay', 585) },
  { id: 'low', x: 1410, y: 1620, w: 860, h: 284, title: 'Cut at its bottom', files: picture('cart', 585) },
  { id: 'narrow', x: 2350, y: 1060, w: 60, h: 844, title: 'Too narrow for its title', files: picture('done', 585) },
  { id: 'under', x: 2550, y: 1060, w: 300, h: 650, title: 'Under', files: picture('addr', 585) },
  { id: 'over', x: 2700, y: 1260, w: 300, h: 650, title: 'Over it', files: picture('pay', 585) },
  // Neither has a place: they are skipped.
  { id: 'flat', x: 0, y: 0, w: 390, h: 0, title: 'No height' },
  { id: 'lost', x: Number.NaN, y: 0, w: 390, h: 844, title: 'No place' },
]

/** A board in every state, and every way to fail. */
export function StatesPage() {
  const [arrived, setArrived] = createSignal(false)
  const [last, setLast] = createSignal('none')
  const boards = createMemo<Board[]>(() =>
    STATES.map((b) => (b.id === 'pay' && arrived() ? { ...b, state: 'ready', files: picture('pay-before', 585) } : b)),
  )
  return (
    <Whole
      title="Canvas, boards"
      tag="st"
      last={last()}
      buttons={<Acts tag="st" acts={[['arrive', 'The drawing arrives', () => setArrived((a) => !a)]]} />}
    >
      <Canvas
        testTag="st-canvas"
        weight={1}
        label="A board in every state"
        boards={boards()}
        selected={['round', 'square']}
        onPress={(board, x, y) => setLast(`press ${place(board, x, y)}`)}
      />
    </Whole>
  )
}

const PINNED: CanvasPin[] = [
  { id: 'draft', board: 'cart', x: 0.25, y: 0.2, n: 1 },
  { id: 'waiting', board: 'cart', x: 0.75, y: 0.2, n: 2, state: 'waiting' },
  { id: 'doing', board: 'cart', x: 0.25, y: 0.4, n: 3, state: 'doing' },
  { id: 'done', board: 'cart', x: 0.75, y: 0.4, n: 4, state: 'done' },
  { id: 'active', board: 'cart', x: 0.5, y: 0.6, n: 5, active: true },
  { id: 'none', board: 'cart', x: 0.5, y: 0.8 },
  { id: 'blue', board: 'done', x: 0.25, y: 0.2, n: 10, hue: 'blue' },
  { id: 'teal', board: 'done', x: 0.75, y: 0.2, n: 99, state: 'waiting', hue: 'teal' },
  { id: 'amber', board: 'done', x: 0.25, y: 0.4, n: 100, state: 'doing', hue: 'amber' },
  { id: 'rose', board: 'done', x: 0.75, y: 0.4, n: 999, state: 'done', hue: 'rose' },
  { id: 'corner', board: 'done', x: 1, y: 1, n: 7, a11y: 'The corner' },
  { id: 'past', board: 'done', x: 1.5, y: -1, n: 8 },
  { id: 'near-1', board: 'addr', x: 0.5, y: 0.5, n: 11 },
  { id: 'near-2', board: 'addr', x: 0.54, y: 0.5, n: 12 },
  { id: 'dim', board: 'slow', x: 0.5, y: 0.5, n: 13, state: 'done' },
  // Nowhere: its board isn't there.
  { id: 'gone', board: 'gone', x: 0.5, y: 0.5, n: 14 },
]

/** A pin in every state, on white and on dark, at the edges, close together and on a board that isn't there. */
export function PinsPage() {
  const [last, setLast] = createSignal('none')
  return (
    <Whole title="Canvas, pins" tag="pn" last={last()}>
      <Canvas
        testTag="pn-canvas"
        weight={1}
        label="Notes in every state"
        boards={[
          screen('cart', 0, 0),
          screen('done', 470, 0),
          screen('addr', 940, 0),
          screen('slow', 1410, 0, { dim: true }),
        ]}
        pins={PINNED}
        onOpen={(pin) => setLast(`open ${pin}`)}
        onPress={(board, x, y) => setLast(`press ${place(board, x, y)}`)}
      />
    </Whole>
  )
}

/** Labels over and under, with a dot, a size, one that waits for a zoom, and two that would run into each other. */
export function LabelsPage() {
  const [last, setLast] = createSignal('none')
  return (
    <Whole title="Canvas, labels" tag="lb" last={last()}>
      <Canvas
        testTag="lb-canvas"
        weight={1}
        label="Names over and under"
        boards={[screen('cart', 0, 0), screen('addr', 470, 0), screen('pay', 940, 0, { title: undefined })]}
        labels={[
          { id: 'over', x: 0, y: 0, text: 'Over the titles', detail: 'and what it says more' },
          { id: 'no-title', x: 940, y: 0, text: 'Over a board with none', role: 'title' },
          { id: 'under', x: 0, y: 844, text: 'Under it', detail: 'On a second line', place: 'below' },
          { id: 'dot', x: 470, y: 844, text: 'With a dot', hue: 'teal', place: 'below' },
          { id: 'cut', x: 940, y: 844, text: 'A name that is much too long for its place', place: 'below' },
          { id: 'next', x: 1200, y: 844, text: 'The next one', place: 'below' },
          { id: 'close', x: 0, y: 1040, text: 'Only from half its size', role: 'small', place: 'below', minZoom: 0.5 },
        ]}
        onSelect={(id) => setLast(`select ${id}`)}
      />
    </Whole>
  )
}

/** One picture at four widths that say how wide they are: which one is fetched for this zoom and this screen. */
export function WidthsPage() {
  const [view, setView] = createSignal<CanvasView>({ boards: ['widths'] })
  const [last, setLast] = createSignal('nowhere yet')
  return (
    <Whole
      title="Canvas, widths"
      tag="wt"
      last={last()}
      buttons={
        <Acts
          tag="wt"
          acts={[
            ['quarter', '25 %', () => setView({ x: -600, y: -100, w: 1600, h: 1200 })],
            ['board', 'The board', () => setView({ boards: ['widths'] })],
            ['largest', '400 %', () => setView({ x: 150, y: 300, w: 20, h: 20 })],
          ]}
        />
      }
    >
      <Canvas
        testTag="wt-canvas"
        weight={1}
        label="A picture at four widths"
        boards={[
          {
            ...{ id: 'widths', x: 0, y: 0, w: 320, h: 640, title: '160, 320, 640, 1280' },
            files: [160, 320, 640, 1280].map((w) => ({ w, ...file(`width-${w}.webp`, `width-${w}`) })),
          },
        ]}
        view={view()}
        onRegion={(...region) => setLast(described(region))}
      />
    </Whole>
  )
}

const ORDERS: Record<string, Board[]> = {
  row: ['cart', 'addr', 'pay', 'done'].map((id, i) => screen(id as 'cart', i * 470, 0)),
  square: ['done', 'cart', 'pay', 'addr'].map((id, i) => screen(id as 'cart', (i % 2) * 470, Math.floor(i / 2) * 924)),
  less: ['cart', 'done', 'kept'].map((id, i) => screen(id as 'cart', i * 470, 0)),
}
const STOPS: (CanvasCursor | null)[] = [
  { board: 'cart', x: 0.3, y: 0.2, label: 'Claude Code' },
  { board: 'pay', x: 0.7, y: 0.6, label: 'Claude Code' },
  { board: 'gone', label: 'Claude Code' },
  null,
]

/** Boards that change place, come and go together, and an agent's cursor that goes from one to the next. */
export function ChangesPage() {
  const [order, setOrder] = createSignal('row')
  const [stop, setStop] = createSignal(0)
  return (
    <Whole
      title="Canvas, what changes"
      tag="ch"
      last={`${order()}, cursor on ${STOPS[stop()]?.board ?? 'none'}`}
      buttons={
        <Acts
          tag="ch"
          acts={[
            ['row', 'In a row', () => setOrder('row')],
            ['square', 'Two by two', () => setOrder('square')],
            ['less', 'Two go, one comes', () => setOrder('less')],
            ['cursor', 'The cursor', () => setStop((i) => (i + 1) % STOPS.length)],
          ]}
        />
      }
    >
      <Canvas
        testTag="ch-canvas"
        weight={1}
        label="Checkout, as it changes"
        boards={ORDERS[order()] ?? []}
        pins={[{ id: 'n1', board: 'cart', x: 0.5, y: 0.5, n: 1, state: 'doing' }]}
        cursor={STOPS[stop()] ?? undefined}
      />
    </Whole>
  )
}

/**
 * A screen that plays, alone on the surface or beside others. In the params: `board` (cart, addr, pay, done, fold, wide;
 * else cart), `page` ({ w, h }), `path` (another file: missing.html, never.html).
 */
export function PlayingPage() {
  const { params } = usePage()
  const first = typeof params.board === 'string' && PLAYS.includes(params.board) ? params.board : 'cart'
  const size = params.page as { w: number; h?: number } | undefined
  const start = (board: string, page = size): CanvasPlaying => ({
    ...playingOf(board, page),
    ...(typeof params.path === 'string' ? { src: file(params.path) } : {}),
  })
  const [playing, setPlaying] = createSignal<CanvasPlaying | null>(start(first))
  const [view, setView] = createSignal<CanvasView>({ boards: [first] })
  const [last, setLast] = createSignal('none')
  return (
    <Whole
      title="Canvas, a page that plays"
      tag="pl"
      last={last()}
      buttons={
        <Acts
          tag="pl"
          acts={[
            ['play', 'Play', () => setPlaying(start(first))],
            ['stop', 'Stop', () => setPlaying(null)],
            ['narrow', '320 wide', () => setPlaying(start(first, { w: 320 }))],
            ['twice', 'Twice as wide', () => setPlaying(start(first, { w: 780, h: 1688 }))],
            ['near', 'Near', () => setView({ boards: [first] })],
            ['larger', 'Larger', () => setView({ by: 1.35 })],
            ['smaller', 'Smaller', () => setView({ by: 1 / 1.35 })],
            ['all', 'All', () => setView({ all: true })],
          ]}
        />
      }
    >
      <Canvas
        testTag="pl-canvas"
        weight={1}
        label="Checkout, playing"
        boards={CHECKOUT}
        pins={[
          { id: 'under', board: first, x: 0.5, y: 0.5, n: 1 },
          { id: 'beside', board: first === 'addr' ? 'cart' : 'addr', x: 0.5, y: 0.5, n: 2 },
        ]}
        selected={first}
        bar={<IconButton testTag="pl-bar" icon="square" label="Stop" onPress={() => setPlaying(null)} />}
        view={view()}
        playing={playing()}
        onPress={(board, x, y) => {
          setLast(`press ${place(board, x, y)}`)
          setPlaying(null)
        }}
        onReady={() => setLast('ready')}
        onLink={(href) => {
          setLast(`link ${href}`)
          const board = screenOf(href)
          if (board) setView({ boards: [board] })
        }}
        onError={(message) => setLast(`error ${message}`)}
        onDismiss={() => {
          setLast('dismiss')
          setPlaying(null)
        }}
      />
    </Whole>
  )
}

/** A few boards that don't move, between other things in a page that scrolls; one with no height given, one with nothing. */
export function StillPage() {
  const [selected, setSelected] = createSignal<string | null>('pay')
  const [last, setLast] = createSignal('none')
  return (
    <Page title="Canvas, still">
      <Scroll weight={1}>
        <Column gap={20} padding={16}>
          <Last tag="sl">{last()}</Last>
          <Section title="STILL: A DRAG SCROLLS THE PAGE">
            <Canvas
              testTag="sl-canvas"
              height={280}
              mode="still"
              label="The way through"
              boards={CHECKOUT.slice(0, 4)}
              selected={selected()}
              onPress={(board, x, y) => {
                setLast(`press ${place(board, x, y)}`)
                setSelected(board)
              }}
              onSelect={setSelected}
            />
          </Section>
          <Section title="BROWSE: THE CANVAS TAKES THE DRAG">
            <Canvas testTag="sl-browse" height={280} label="The slow ones" boards={CHECKOUT.slice(4, 6)} />
          </Section>
          <Section title="NOTHING IN IT">
            <Canvas testTag="sl-empty" height={80} label="Nothing yet" boards={[]} onPress={() => setLast('press')} />
          </Section>
          <Section title="ONLY A NAME">
            <Canvas
              testTag="sl-words"
              height={120}
              label="A name"
              labels={[{ id: 'soon', x: 0, y: 0, text: 'The first screen comes here' }]}
            />
          </Section>
          <Section title="NO HEIGHT (400)">
            <Canvas testTag="sl-tall" label="Bigger screens" boards={CHECKOUT.slice(6)} map={false} />
          </Section>
          <Text role="small" tone="secondary">
            The end of the page.
          </Text>
        </Column>
      </Scroll>
    </Page>
  )
}
