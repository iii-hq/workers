/**
 * Lanes shows its children (one List per lane) side by side when two columns
 * fit, else one per page under a tab strip. Keep `selected` in a signal `onSelect` updates.
 */
import {
  Badge,
  Button,
  Column,
  createList,
  createSignal,
  defineApp,
  type Hue,
  Lanes,
  List,
  ListRow,
  Page,
  Row,
  Text,
} from '@iii-dev/native-ui'

interface Ticket {
  id: string
  title: string
  owner: string
  hue: Hue
}

const TITLES = ['Backlog', 'Doing', 'Done']
const OWNERS: [string, Hue][] = [
  ['Ada', 'blue'],
  ['Grace', 'purple'],
  ['Linus', 'teal'],
  ['Claude', 'amber'],
]

const ticket = (lane: number, n: number): Ticket => {
  const [owner, hue] = OWNERS[(lane + n) % OWNERS.length]
  return { id: `${lane}-${n}`, title: `${TITLES[lane]} ticket ${n + 1}`, owner, hue }
}

function Root() {
  const lanes = [6, 3, 4].map((count, lane) =>
    createList<Ticket>({ key: 'id', items: Array.from({ length: count }, (_, n) => ticket(lane, n)) }),
  )
  const [selected, setSelected] = createSignal(1)
  let added = 0
  const add = () => {
    const lane = selected()
    lanes[lane].splice(0, 0, { id: `new-${added}`, title: `New ticket ${++added}`, owner: 'You', hue: 'green' })
  }
  return (
    <Page title="Lanes" subtitle={`Selected: ${TITLES[selected()]}`}>
      <Column weight={1} gap={0}>
        <Row padding={[8, 16]} gap={8} align="center">
          <Text role="small" tone="muted" weight={1}>
            Wide: columns. Narrow: tabs.
          </Text>
          <Button small kind="outline" icon="plus" onPress={add}>
            {`Add to ${TITLES[selected()]}`}
          </Button>
        </Row>
        <Lanes
          weight={1}
          titles={TITLES}
          counts={lanes.map((l) => String(l.items().length))}
          selected={selected()}
          onSelect={setSelected}
          laneWidth={280}
        >
          {lanes.map((source) => (
            <List
              source={source}
              dividers
              templates={[
                (row) => (
                  <ListRow
                    title={row.title}
                    subtitle={row.owner}
                    icon="ticket"
                    trailing={<Badge hue={row.hue}>{row.owner}</Badge>}
                  />
                ),
              ]}
            />
          ))}
        </Lanes>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 2, pages: { root: Root } })
