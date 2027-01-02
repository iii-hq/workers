/** Catalogue 7, the pieces around a surface: Compare, Blocks and Pin, alone and bound to the rows of a List. */
import {
  type Block,
  Blocks,
  Button,
  Column,
  Compare,
  type CompareMode,
  createList,
  createSignal,
  defineApp,
  defineWidget,
  type HostFile,
  List,
  ListRow,
  Page,
  Pin,
  type PinState,
  Widget,
} from '@iii-dev/native-ui'

const file = (path: string, key?: string): HostFile => ({
  fn: 'demo::file',
  payload: { path },
  ...(key ? { key } : {}),
})

const MODES: CompareMode[] = ['wipe', 'side', 'hold']
const ROUND: Block[] = [{}, { state: 'past', w: 2 }, { state: 'doing', hue: 'teal' }, { state: 'todo', w: 4 }]

function Root() {
  const [step, setStep] = createSignal(0)
  const notes = createList({
    key: 'id',
    items: [
      {
        id: 'n1',
        words: 'Only the postcode',
        n: 1,
        state: 'done' as PinState,
        after: file('addr.webp', 'a4'),
        round: ROUND,
      },
      {
        id: 'n2',
        words: 'Say what Pix saves',
        n: 2,
        state: 'doing' as PinState,
        after: file('pay.webp', 'p4'),
        round: [{}],
      },
    ],
  })
  return (
    <Page title="Round 4">
      <Column gap={12}>
        <Compare
          testTag="compare"
          label="Payment"
          before={file('pay-3.webp', 'p3')}
          after={file('pay.webp', 'p4')}
          beforeLabel="Before, round 3"
          afterLabel="Now"
          aspect={0.46}
          mode={MODES[step()]}
          at={step() === 0 ? 0.25 : undefined}
          fold
          fit="cover"
          region={step() === 1 ? [0, 0.25, 1, 0.5] : undefined}
          height={320}
          radius={12}
          pins={[
            { x: 0.5, y: 0.2, n: 2, state: 'done' },
            { x: 0.5, y: 0.93, n: 3, hue: 'rose', active: true, side: 'after' },
          ]}
        />
        <Button testTag="next" text="Next" onPress={() => setStep((s) => s + 1)} />
        <Blocks
          testTag="blocks"
          label="1 of 4 screens is drawn"
          size={step() ? 'tile' : 'line'}
          items={ROUND.slice(step())}
        />
        <Pin testTag="pin" n={step() + 1} state={step() ? 'waiting' : 'draft'} hue={step() ? 'amber' : 'none'} />
        <List
          testTag="notes"
          source={notes}
          templates={[
            (note) => (
              <Column>
                <ListRow
                  title={note.words}
                  leading={<Pin n={note.n} state={note.state} />}
                  trailing={<Blocks label={note.words} items={note.round} />}
                  onPress={(row) => notes.update(row.id, { state: 'done' })}
                />
                <Compare label={note.words} after={note.after} height={96} />
              </Column>
            ),
          ]}
        />
      </Column>
    </Page>
  )
}

const round = defineWidget({
  title: 'A round',
  icon: 'layers',
  sizes: ['M'],
  view: () => (
    <Widget title="Round 4">
      <Compare label="Payment" after={file('pay.webp', 'p4')} height={80} />
      <Blocks label="1 of 4 screens is drawn" size="tile" items={ROUND} />
    </Widget>
  ),
})

defineApp({ catalog: 7, pages: { root: Root }, widgets: { round } })
