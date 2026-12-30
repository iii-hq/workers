/**
 * Tiles is a page of a few things of different sizes that arranges itself by
 * its own width. `ids` name the children, in their order; each layout says
 * which stands where from a width on, and the last that fits holds. A tile
 * that another layout moves is the same tile: it keeps what is typed in it.
 */
import {
  Card,
  Column,
  createSignal,
  defineApp,
  For,
  type Hue,
  Page,
  Ring,
  Text,
  TextField,
  Tiles,
} from '@iii-dev/native-ui'

const PROJECTS: { id: string; name: string; hue: Hue; done: number; all: number }[] = [
  { id: 'webhooks', name: 'Webhooks v2', hue: 'blue', done: 24, all: 44 },
  { id: 'billing', name: 'Billing migration', hue: 'purple', done: 19, all: 50 },
  { id: 'mobile', name: 'Mobile onboarding', hue: 'teal', done: 35, all: 43 },
  { id: 'search', name: 'Search v2', hue: 'rose', done: 4, all: 26 },
]
const IDS = PROJECTS.map((p) => p.id)

function Root() {
  const [note, setNote] = createSignal('')
  return (
    <Page title="All projects">
      <Column weight={1} padding={16}>
        <Tiles
          weight={1}
          ids={['you', 'week', ...IDS]}
          layouts={[
            // On a phone: one under another, the projects two by two.
            {
              rows: [
                { each: ['you', 'week'], min: 280 },
                { each: IDS, min: 130 },
              ],
            },
            // Side by side, what waits twice as wide; the projects take the height that is left.
            {
              from: 640,
              rows: [{ cells: [{ w: 2, tiles: ['you'] }, { tiles: ['week'] }] }, { each: IDS, min: 130, grow: true }],
            },
          ]}
        >
          <Card tone="attention" gap={8}>
            <Text role="strong">How long should both keys work?</Text>
            <TextField value={note()} onChange={setNote} placeholder="Say it in your words" />
          </Card>
          <Card gap={2}>
            <Text role="display">23</Text>
            <Text role="small" tone="muted">
              done this week
            </Text>
          </Card>
          <For each={PROJECTS}>
            {(p) => (
              <Card gap={8}>
                <Text role="smallStrong" maxLines={1}>
                  {p.name}
                </Text>
                <Column weight={1} align="center" justify="center">
                  <Ring
                    label={`${p.name}, ${p.done} of ${p.all} done`}
                    hue={p.hue}
                    parts={[{ state: 'done', value: p.done }]}
                    total={p.all}
                    text={String(Math.round((100 * p.done) / p.all))}
                    unit="%"
                  />
                </Column>
              </Card>
            )}
          </For>
        </Tiles>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
