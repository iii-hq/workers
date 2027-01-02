/**
 * The chess club of the playground's written run: a square per board, the
 * game on the one you pick, and who leads the evening.
 */
import {
  Avatar,
  Badge,
  Blocks,
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  defineApp,
  For,
  type Hue,
  Icon,
  iii,
  Meter,
  onCleanup,
  onMount,
  Page,
  Row,
  Scroll,
  Text,
  Tiles,
} from '@iii-dev/native-ui'

interface Player {
  name: string
  hue: Hue
  points: number
  rating: number[]
}
const PLAYERS: Player[] = [
  { name: 'Ingrid', hue: 'purple', points: 4.5, rating: [1710, 1722, 1741, 1738, 1762, 1779, 1802] },
  { name: 'Tomasz', hue: 'blue', points: 4, rating: [1820, 1811, 1816, 1797, 1804, 1809, 1812] },
  { name: 'Wren', hue: 'green', points: 3.5, rating: [1432, 1470, 1499, 1541, 1580, 1604, 1655] },
  { name: 'Baptiste', hue: 'amber', points: 3, rating: [1650, 1644, 1661, 1650, 1632, 1641, 1638] },
  { name: 'Old Mr Katz', hue: 'rose', points: 2.5, rating: [1905, 1890, 1884, 1870, 1866, 1851, 1849] },
  { name: 'Yara', hue: 'teal', points: 2, rating: [1288, 1310, 1302, 1345, 1371, 1390, 1402] },
]

interface Board {
  id: string
  white: number
  black: number
  /** What white has of the game, 0 to 100. */
  edge: number
  moves: string[]
  over: string | null
}
const BOARDS: Board[] = [
  { id: 'b1', white: 0, black: 1, edge: 64, moves: ['Nf5', 'g6', 'Nh6+', 'Kg7'], over: null },
  { id: 'b2', white: 2, black: 4, edge: 71, moves: ['Rd7', 'Qc5', 'Qh4', 'h5'], over: null },
  { id: 'b3', white: 3, black: 5, edge: 38, moves: ['c4', 'd5', 'cxd5', 'Nxd5'], over: null },
  { id: 'b4', white: 1, black: 2, edge: 50, moves: ['Ke2', 'Ke7'], over: 'Draw, both sighed' },
  { id: 'b5', white: 4, black: 0, edge: 6, moves: ['Kh1', 'Qg2#'], over: 'Ingrid won in 31' },
  { id: 'b6', white: 5, black: 3, edge: 92, moves: ['Re8+', 'resigns'], over: 'Yara won in 44' },
]
const NEXT = ['Bd3', 'Nc6', 'Rfe1', 'Qe7', 'h4', 'a5', 'Nxe5', 'f6', 'Qg4', 'Kh8']

function Root() {
  const [boards, setBoards] = createSignal(BOARDS)
  const [picked, setPicked] = createSignal('b1')
  const [who, setWho] = createSignal(2)
  const board = createMemo(() => boards().find((b) => b.id === picked()) ?? boards()[0])
  const player = () => PLAYERS[who()]
  const playing = createMemo(() => boards().filter((b) => !b.over).length)
  onMount(() => {
    let turn = 0
    const timer = setInterval(() => {
      const open = boards().filter((b) => !b.over)
      const at = open[turn % Math.max(1, open.length)]
      if (!at) return
      const edge = Math.min(97, Math.max(3, at.edge + Math.round((Math.random() - 0.45) * 22)))
      const won = edge > 94 ? at.white : edge < 6 ? at.black : null
      const over = won === null ? null : `${PLAYERS[won].name} won`
      const move = NEXT[turn++ % NEXT.length]
      setBoards(boards().map((b) => (b === at ? { ...b, edge, over, moves: [...b.moves, move].slice(-4) } : b)))
      if (over) iii.ui.toast(over)
    }, 1400)
    onCleanup(() => clearInterval(timer))
  })

  const Side = (props: { player: number; piece: string }) => (
    <Row gap={10}>
      <Avatar name={PLAYERS[props.player].name} hue={PLAYERS[props.player].hue} size={34} />
      <Column gap={0}>
        <Text role="strong">{PLAYERS[props.player].name}</Text>
        <Text role="small" tone="muted">
          {props.piece}
        </Text>
      </Column>
    </Row>
  )

  return (
    <Page title="Chess club" subtitle="Thursday evening, round six">
      <Scroll weight={1}>
        <Column padding={16}>
          <Tiles
            ids={['boards', 'game', 'table', 'rating']}
            layouts={[
              { rows: [{ each: ['boards', 'game', 'table', 'rating'], min: 300 }] },
              {
                from: 720,
                rows: [
                  {
                    cells: [
                      { w: 4, tiles: ['boards', 'table'] },
                      { w: 5, tiles: ['game', 'rating'] },
                    ],
                  },
                ],
              },
            ]}
          >
            <Card gap={12}>
              <Text role="heading">{playing() ? `${playing()} boards still play` : 'Everybody is done'}</Text>
              <Blocks
                size="square"
                side={44}
                label={`${boards().length - playing()} of ${boards().length} games are over`}
                selected={picked()}
                onSelect={setPicked}
                items={boards().map((b, i) => ({
                  id: b.id,
                  state: b.over ? 'done' : 'doing',
                  hue: i % 2 ? 'amber' : 'none',
                  label: `Board ${i + 1}, ${PLAYERS[b.white].name} and ${PLAYERS[b.black].name}`,
                }))}
              />
              <Text role="small" tone="muted">
                A striped one is being played. Press one to watch it.
              </Text>
            </Card>
            <Card gap={14}>
              <Row justify="spaceBetween">
                <Side player={board().white} piece="White" />
                <Side player={board().black} piece="Black" />
              </Row>
              <Meter
                values={[board().edge, 100 - board().edge]}
                tones={['faint', 'default']}
                hues={['none', 'purple']}
                labels={['White', 'Black']}
                thickness={16}
              />
              <Row gap={8} wrap>
                <For each={board().moves}>
                  {(m, i) => <Badge variant={i() === board().moves.length - 1 ? 'accent' : 'default'}>{m}</Badge>}
                </For>
              </Row>
              <Text role="small" tone={board().over ? 'success' : 'muted'}>
                {board().over ?? (board().edge > 50 ? 'White is better' : 'Black is better')}
              </Text>
            </Card>
            <Card gap={4}>
              <Text role="strong">The evening so far</Text>
              <For each={PLAYERS}>
                {(p, i) => (
                  <Card selected={who() === i()} onPress={() => setWho(i())}>
                    <Row gap={10}>
                      <Text role="strong" tone="muted" width={16}>
                        {String(i() + 1)}
                      </Text>
                      <Text weight={1}>{p.name}</Text>
                      <Icon name="crown" size={16} hue="amber" visible={i() === 0} />
                      <Text role="strong">{String(p.points)}</Text>
                    </Row>
                  </Card>
                )}
              </For>
            </Card>
            <Card gap={8}>
              <Row justify="spaceBetween">
                <Text role="strong">{`${player().name} this season`}</Text>
                <Text role="strong">{String(player().rating[6])}</Text>
              </Row>
              <Chart
                height={150}
                series={player().rating}
                hues={[player().hue]}
                min={Math.min(...player().rating) - 20}
                max={Math.max(...player().rating) + 20}
                labels={['Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']}
                axes
                yLabels={false}
                a11yLabel={`Rating of ${player().name} since June`}
              />
            </Card>
          </Tiles>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
