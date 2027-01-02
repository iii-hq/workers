/** Catalogue 8's edges: what can be picked on a Ring, a Blocks and a Timeline, the steps of a Sentence, the tiles of a Tiles. */
import {
  Blocks,
  Chart,
  Column,
  createSignal,
  defineApp,
  iii,
  Lanes,
  type Part,
  Ring,
  Sentence,
  Text,
  Tiles,
  type TilesLayout,
  Timeline,
} from '../../src/index'

const [log, setLog] = createSignal<string[]>([])
const add = (...what: unknown[]) =>
  setLog((l) => [...l, what.map((v) => (v === undefined ? '-' : String(v))).join(' ')])

const PARTS: Part[] = [{ state: 'done', value: 1 }]

function Picks() {
  return (
    <Column>
      <Ring
        testTag="ring"
        label="Two steps"
        parts={PARTS}
        arcs={[{ id: 'a', label: 'A', parts: PARTS }]}
        onSelect={(a) => add('ring', a)}
      />
      <Ring testTag="bare" label="No steps" parts={PARTS} onSelect={(a) => add('bare', a)} />
      <Ring testTag="still" label="No touch" parts={PARTS} arcs={[{ id: 'a', label: 'A' }]} />
      <Blocks
        testTag="blocks"
        label="1 of 2"
        items={[{ id: 'k1', ask: true }, {}]}
        onSelect={(id) => add('blocks', id)}
      />
      <Timeline
        testTag="time"
        from={0}
        to={1000}
        onSelect={(...args) => add('time', ...args)}
        tracks={[
          {
            id: 'p',
            label: 'A project',
            spans: [
              { id: 's', from: 10, to: 20, items: [{ id: 'k1' }, {}] },
              { id: 'late', from: 20, due: 30, lands: 40 },
            ],
            marks: [{ at: 5, id: 'm' }],
          },
          { id: 'old', label: 'A schedule', marks: [{ at: 5, id: 'm' }] },
        ]}
      />
      <Chart testTag="line" series={[1, 2, 3]} ahead={[4, 5]} onSelect={(i) => add('line', i)} />
      <Sentence
        testTag="say"
        parts={[
          'With',
          { id: 'agents', text: '1 agent', step: true, min: true },
          'and',
          { id: 'hours', text: '8 hours' },
          { text: 'late', tone: 'attention' },
        ]}
        onChange={(id, by) => add('change', id, by)}
        onSelect={(id) => add('say', id)}
      />
      <Sentence testTag="off" visible={false} parts={[{ id: 'n', text: '1', step: true }]} onChange={() => {}} />
      <Lanes testTag="lanes" titles={['To do', 'Done']} folded={[false, true]} onSelect={(i) => add('lanes', i)}>
        <Text>Nothing</Text>
        <Text>All of it</Text>
      </Lanes>
      <Text testTag="log">{log().join(', ')}</Text>
    </Column>
  )
}

const WIDE: TilesLayout = {
  from: 600,
  rows: [
    { cells: [{ w: 2, tiles: ['a', 'lost'] }, { tiles: ['hidden', 'b'] }] },
    { each: ['a', 'c'], min: 100, grow: true },
  ],
}

function Board() {
  const [ids, setIds] = createSignal(['a', 'b', 'hidden', 'c', 'a'])
  const [layouts, setLayouts] = createSignal<TilesLayout[]>([{ rows: [{ each: ['c', 'b', 'a'], min: 120 }] }, WIDE])
  iii.on<string>('demo::on-tiles', {}, (step) => {
    if (step === 'none') setLayouts([])
    else setIds((all) => [...all].reverse())
  })
  return (
    <Tiles testTag="tiles" ids={ids()} layouts={layouts()} gap={10}>
      <Text testTag="a">A</Text>
      <Text testTag="b">B</Text>
      <Text testTag="hidden" visible={false}>
        Not now
      </Text>
      <Text testTag="c">C</Text>
      <Text testTag="again">A, once more</Text>
      <Text testTag="nameless">Nobody calls it</Text>
    </Tiles>
  )
}

defineApp({ catalog: 8, pages: { root: Picks, board: Board } })
