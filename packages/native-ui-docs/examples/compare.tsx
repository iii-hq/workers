/**
 * Compare shows before and after of one picture: cut at a line the person
 * drags (`wipe`), side by side, or the before while it is held. With `fold`,
 * on a foldable held as a book, the hinge is the line. `pins` are the notes
 * that asked for the change.
 */
import { Column, Compare, type CompareMode, createSignal, defineApp, Page, Scroll, Segmented } from '@iii-dev/native-ui'

const MODES: CompareMode[] = ['wipe', 'side', 'hold']
const round = (n: number) => ({ fn: 'docs::shots::file', payload: { path: `pay-${n}.webp` }, key: `round-${n}` })

function Root() {
  const [mode, setMode] = createSignal(0)
  return (
    <Page title="Payment" subtitle="Before and after round 4">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Segmented options={['Wipe', 'Side by side', 'Hold']} selected={mode()} onSelect={setMode} />
          <Compare
            label="Payment, round 3 and now"
            before={round(3)}
            after={round(4)}
            beforeLabel="Round 3"
            afterLabel="Now"
            aspect={390 / 844}
            height={460}
            width={-1}
            mode={MODES[mode()]}
            at={0.4}
            fold
            pins={[{ x: 0.5, y: 0.82, n: 2, state: 'done' }]}
          />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 7, pages: { root: Root } })
