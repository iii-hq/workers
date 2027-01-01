/** Catalogue 8, a page made of tiles: Tiles with a layout per width, a Spine, a board with a folded lane, a Sentence that counts. */
import {
  type BlockState,
  Button,
  Card,
  createSignal,
  defineApp,
  For,
  Lanes,
  Page,
  Sentence,
  Show,
  Spine,
  Text,
  Tiles,
  type TilesLayout,
} from '@iii-dev/native-ui'

const LAYOUTS: TilesLayout[] = [
  { rows: [{ each: ['web', 'docs', 'new'], min: 150 }, { cells: [{ tiles: ['next', 'say'] }] }] },
  {
    from: 900,
    rows: [
      {
        cells: [
          { w: 2, tiles: ['next'] },
          { width: 352, tiles: ['say', 'lost'], grow: 'say' },
        ],
        height: 200,
      },
      { grow: true, each: ['web', 'docs', 'new'], min: 200 },
    ],
  },
]
const STATES: BlockState[] = ['todo', 'doing', 'review', 'done']

function Root() {
  const [agents, setAgents] = createSignal(3)
  const [more, setMore] = createSignal(false)
  const [folded, setFolded] = createSignal(true)
  const [lane, setLane] = createSignal(0)
  const ids = () => ['web', 'docs', 'next', 'say', ...(more() ? ['new'] : [])]
  return (
    <Page title="Pulse">
      <Tiles testTag="pulse" ids={ids()} layouts={LAYOUTS} gap={10}>
        <Card testTag="web">
          <Text>Webhooks v2</Text>
        </Card>
        <Card testTag="docs">
          <Text>Docs site</Text>
        </Card>
        <Spine
          testTag="next"
          labelWidth={72}
          items={[
            { label: 'Now', mark: 'now' },
            { label: 'Dec 20', detail: '2 days', mark: 'due', tone: 'attention' },
            { label: 'Dec 22', mark: 'ask' },
          ]}
        >
          <Text>Friday</Text>
          <Text>Signed payloads</Text>
          <Text>Choose the audit firm</Text>
        </Spine>
        <Sentence
          testTag="say"
          a11yLabel="How fast it goes"
          parts={[
            'With',
            {
              id: 'agents',
              text: `${agents()} agents`,
              label: 'agents at work',
              step: true,
              min: agents() === 1,
              max: agents() === 5,
            },
            'it lands on',
            { text: agents() > 3 ? 'Jan 5' : 'Jan 9', tone: agents() > 3 ? 'success' : 'attention' },
            '.',
          ]}
          onChange={(_, by) => setAgents((n) => n + by)}
        />
        <Show when={more()}>
          <Card testTag="new">
            <Text>Search v2</Text>
          </Card>
        </Show>
      </Tiles>
      <Lanes
        testTag="board"
        titles={['Backlog', 'Doing', 'Review', 'Done']}
        counts={['6', '4', '3', '24']}
        marks={[
          ...STATES.slice(0, 3).map((state) => ({ state, hue: 'teal' as const })),
          { icon: 'circle-check', tone: 'success' },
        ]}
        folded={[false, false, false, folded()]}
        selected={lane()}
        onSelect={(i) => {
          setLane(i)
          if (i === 3) setFolded(false)
        }}
      >
        <For each={STATES}>{(state) => <Text>{state}</Text>}</For>
      </Lanes>
      <Button testTag="more" text="A new project" onPress={() => setMore(true)} />
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
