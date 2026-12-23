/**
 * Video plays a recording the worker has, in the page. Nothing is fetched
 * before the person taps it or `at` asks for a moment, so give it a `poster`
 * or at least `seconds`. `marks` are the moments worth going to; `at` goes to
 * one each time it is set, also the same one again, as its signal speaks each
 * time (never feed it what `onTime` says: the bar would pull against the
 * person).
 */
import { Column, createSignal, defineApp, For, ListRow, Page, Scroll, Video } from '@iii-dev/native-ui'

const RECORDING = { fn: 'docs::shots::file', payload: { path: 'pay.mp4' }, key: '71be04d' }

const MARKS = [
  { at: 2.5, label: 'The coupon is accepted' },
  { at: 6, label: 'Pay is pressed', tone: 'attention' as const },
  { at: 10.5, label: 'The receipt', tone: 'success' as const },
]

function Root() {
  const [at, setAt] = createSignal<number | null>(null, { equals: false })
  const [time, setTime] = createSignal(0)
  /** The last moment that passed. */
  const current = () => MARKS.filter((m) => m.at <= time()).pop()
  return (
    <Page title="Video">
      <Scroll weight={1}>
        <Column gap={8}>
          <Video
            src={RECORDING}
            label="Paying with a coupon"
            seconds={14}
            aspect={390 / 844}
            height={420}
            marks={MARKS}
            at={at()}
            onTime={(seconds) => setTime(seconds)}
          />
          <For each={MARKS}>
            {(mark) => (
              <ListRow
                title={mark.label}
                subtitle={`${mark.at.toFixed(1)} s`}
                selected={current() === mark}
                onPress={() => setAt(mark.at)}
              />
            )}
          </For>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
