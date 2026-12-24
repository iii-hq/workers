/**
 * Canvas is a surface with pictures at their places. The app has the camera,
 * the gestures and the files; the script gives the boards and hears what was
 * tapped. `files` is one picture at several widths, of which the app fetches
 * the one it needs; `bar` is what can be done with the selected board; `view`
 * goes somewhere each time its signal is set, to the same place too.
 */
import {
  type Board,
  type BoardState,
  Canvas,
  type CanvasView,
  createSignal,
  defineApp,
  IconButton,
  iii,
  Page,
  Text,
} from '@iii-dev/native-ui'

/** docs::shots::file { path, w, offset, length } → { data, size, mime }, the picture w px wide. */
const picture = (path: string, w: number) => ({ fn: 'docs::shots::file', payload: { path, w }, key: `9f2c1ab:${w}` })

const screen = (id: string, title: string, x: number, state: BoardState = 'ready'): Board => ({
  id,
  title,
  x,
  y: 0,
  w: 390,
  h: 844,
  state,
  files: [320, 640, 1280].map((w) => ({ w, ...picture(`${id}.webp`, w) })),
})

const BOARDS = [
  screen('cart', 'Cart', 0),
  screen('address', 'Address', 470),
  screen('pay', 'Payment', 940, 'drawing'),
  screen('done', 'Order placed', 1410, 'planned'),
]

function Root() {
  const [selected, setSelected] = createSignal<string | null>('cart')
  const [view, setView] = createSignal<CanvasView>()
  const [zoom, setZoom] = createSignal(1)
  return (
    <Page
      title="Checkout"
      subtitle="2 of 4 screens are drawn"
      actions={
        <>
          <IconButton icon="zoom-out" label="Smaller" onPress={() => setView({ by: 1 / 1.35 })} />
          <IconButton icon="zoom-in" label="Larger" onPress={() => setView({ by: 1.35 })} />
          <IconButton icon="maximize" label="See all" onPress={() => setView({ all: true })} />
        </>
      }
      bottom={
        <Text role="small" tone="secondary" align="center" padding={8}>
          {`${Math.round(zoom() * 100)} %`}
        </Text>
      }
    >
      <Canvas
        weight={1}
        label="Checkout, 4 screens"
        boards={BOARDS}
        labels={[{ id: 'phones', x: 0, y: 0, text: 'Phones', detail: '4 screens' }]}
        pins={[
          { id: 'n1', board: 'cart', x: 0.5, y: 0.86, n: 1, state: 'done' },
          { id: 'n2', board: 'address', x: 0.3, y: 0.4, n: 2, state: 'doing' },
        ]}
        cursor={{ board: 'pay', x: 0.6, y: 0.4, label: 'Mira' }}
        selected={selected()}
        view={view()}
        bar={
          <>
            <IconButton icon="scan" label="Go to it" onPress={() => setView({ boards: [selected() ?? 'cart'] })} />
            <IconButton icon="message-square" label="Add a note" onPress={() => iii.ui.toast('A note on it')} />
          </>
        }
        onPress={(board) => setSelected(board)}
        onSelect={(id) => setSelected(id)}
        onOpen={(pin) => iii.ui.toast(`Note ${pin.slice(1)}`)}
        onRegion={(_x, _y, _w, _h, zoom) => setZoom(zoom)}
      />
    </Page>
  )
}

defineApp({ catalog: 7, pages: { root: Root } })
