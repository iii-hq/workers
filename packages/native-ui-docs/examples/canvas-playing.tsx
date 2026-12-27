/**
 * `playing` puts a board's live page in its place, sealed as an HtmlView's:
 * the person taps and scrolls it there, and a link it has goes to the board
 * it names. A tap beside it, or Escape, asks the script to stop.
 */
import { Button, Canvas, type CanvasPlaying, createSignal, defineApp, iii, Page, Show } from '@iii-dev/native-ui'

const file = (path: string) => ({ fn: 'docs::shots::file', payload: { path }, key: '9f2c1ab' })

const BOARDS = ['cart', 'address'].map((id, i) => ({
  id,
  title: id === 'cart' ? 'Cart' : 'Address',
  playable: true,
  x: i * 470,
  y: 0,
  w: 390,
  h: 844,
  files: [{ w: 780, ...file(`${id}.webp`) }],
}))

function Root() {
  const [playing, setPlaying] = createSignal<CanvasPlaying | null>(null)
  const play = (board: string) => setPlaying({ board, src: file(`${board}.html`) })
  const stop = () => setPlaying(null)
  /** A link of the page: another board by its name, or an address to ask about. */
  const follow = (href: string) => {
    const board = BOARDS.find((b) => href === `${b.id}.html`)
    if (board) play(board.id)
    else void iii.openUrl(href)
  }
  return (
    <Page
      title="Checkout"
      actions={
        <Show when={playing()} fallback={<Button small icon="play" text="Play" onPress={() => play('cart')} />}>
          <Button small icon="square" text="Stop" onPress={stop} />
        </Show>
      }
    >
      <Canvas
        weight={1}
        label="Checkout, 2 screens"
        boards={BOARDS}
        playing={playing()}
        onPress={(board) => (playing() ? stop() : board && play(board))}
        onLink={follow}
        onDismiss={stop}
        onError={(message) => iii.ui.toast(message, 'error')}
      />
    </Page>
  )
}

defineApp({ catalog: 7, pages: { root: Root } })
