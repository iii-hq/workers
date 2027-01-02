/** Catalogue 7, the surface: a Canvas with everything it takes, tapped, moved and played. */
import {
  type Board,
  Button,
  Canvas,
  type CanvasMode,
  type CanvasPlaying,
  type CanvasView,
  createSignal,
  defineApp,
  type HostFile,
  IconButton,
  Page,
  Text,
} from '@iii-dev/native-ui'

const file = (path: string, key?: string): HostFile => ({
  fn: 'demo::file',
  payload: { path },
  ...(key ? { key } : {}),
})

const BOARDS: Board[] = [
  {
    ...{ id: 'cart', x: 0, y: 0, w: 390, h: 844, title: 'Cart', playable: true, radius: 40 },
    files: [
      { w: 195, ...file('cart-195.webp', 'c1') },
      { w: 780, ...file('cart-780.webp', 'c2') },
    ],
  },
  { id: 'pay', x: 470, y: 0, w: 390, h: 844, title: 'Payment', state: 'drawing', a11y: 'Payment, round 4' },
  { id: 'done', x: 940, y: -20.5, w: 390, h: 844, state: 'planned', dim: true },
  // It has no place: a number JSON doesn't have goes as null.
  { id: 'lost', x: Number.NaN, y: 0, w: 390, h: 844 },
]

function Root() {
  const [boards, setBoards] = createSignal(BOARDS)
  const [selected, setSelected] = createSignal<string | string[] | null>(null)
  const [mode, setMode] = createSignal<CanvasMode>('browse')
  const [view, setView] = createSignal<CanvasView | null>({ all: true, pad: 16 })
  const [playing, setPlaying] = createSignal<CanvasPlaying | null>(null)
  const [said, setSaid] = createSignal('')
  const play = () => setPlaying({ board: 'cart', src: file('cart.html'), page: { w: 390, h: 844 } })
  return (
    <Page
      title="Checkout"
      actions={
        <>
          <Button testTag="closer" text="Closer" onPress={() => setView({ by: 1.35 })} />
          <Button testTag="point" text="Point" onPress={() => setMode('point')} />
          <Button testTag="both" text="Both" onPress={() => setSelected(['cart', 'pay'])} />
          <Button
            testTag="arrive"
            text="It arrives"
            onPress={() =>
              setBoards((list) =>
                list.map((b) =>
                  b.id === 'pay' ? { ...b, state: 'ready', files: [{ w: 780, ...file('pay-780.webp', 'p2') }] } : b,
                ),
              )
            }
          />
        </>
      }
    >
      <Canvas
        testTag="canvas"
        weight={1}
        label="Checkout, 3 screens"
        boards={boards()}
        labels={[
          { id: 'way', x: 0, y: 0, text: 'The way through', detail: '3 screens' },
          { id: 'under', x: 470, y: 844, text: 'New', role: 'body', hue: 'teal', place: 'below', minZoom: 0.25 },
        ]}
        pins={[
          { id: 'n1', board: 'cart', x: 0.5, y: 0.25, n: 1, state: 'waiting', active: true },
          { id: 'n2', board: 'pay', x: 1, y: 0, n: 2, state: 'done', hue: 'blue', a11y: 'The price' },
        ]}
        selected={selected()}
        mode={mode()}
        view={view()}
        inset={{ top: 12, end: 0, bottom: 132, start: 8 }}
        playing={playing()}
        cursor={{ board: 'pay', x: 0.4, y: 0.6, label: 'Claude Code' }}
        map={false}
        bar={<IconButton testTag="play" icon="play" label="Play" onPress={play} />}
        onPress={(board, x, y) => {
          setSaid(`press ${board} ${x} ${y}`)
          setSelected(board)
        }}
        onLongPress={(board, x, y) => setSaid(`longPress ${board} ${x} ${y}`)}
        onSelect={(id) => {
          setSaid(`select ${id}`)
          setSelected(id)
        }}
        onOpen={(pin) => setSaid(`open ${pin}`)}
        onPlay={(board) => {
          setSaid(`play ${board}`)
          play()
        }}
        onRegion={(x, y, w, h, zoom) => setSaid(`region ${[x, y, w, h, zoom].join(' ')}`)}
        onReady={() => setSaid('ready')}
        onLink={(href) => setSaid(`link ${href}`)}
        onError={setSaid}
        onDismiss={() => {
          setSaid('dismiss')
          setPlaying(null)
        }}
      />
      <Text testTag="said">{said()}</Text>
    </Page>
  )
}

defineApp({ catalog: 7, pages: { root: Root } })
