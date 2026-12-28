/** Declares catalogue 7 and uses what catalogue 8 added. */
import {
  Blocks,
  Chart,
  Column,
  defineApp,
  HeatGrid,
  Lanes,
  Meter,
  Pin,
  Ring,
  Road,
  Sentence,
  Spine,
  Text,
  Tiles,
  Timeline,
} from '../../src/index'

defineApp({
  catalog: 7,
  pages: {
    root: () => (
      <Column>
        <Ring label="Half" parts={[{ state: 'done', value: 1 }]} total={2} />
        <Road label="Lands Dec 22" lands={Date.UTC(2026, 11, 22)} />
        <Tiles ids={['a']}>
          <Text>A</Text>
        </Tiles>
        <Spine items={[{ label: 'Dec 20' }]}>
          <Text>Signed payloads</Text>
        </Spine>
        <Blocks label="1 done" items={[{ id: 'a' }]} hue="teal" side={20} selected="a" onSelect={() => {}} />
        <Meter values={[1]} states={['done']} />
        <Timeline months />
        <Chart
          kind="line"
          series={[1, 2]}
          cone={{ series: 0, low: [1], high: [2] }}
          marks={[{ x: 1, kind: 'due' }]}
          endLabels={['Now']}
          yLabels={false}
          ticks={[{ x: 0, label: 'Dec' }]}
        />
        <Chart kind="bar" series={[1, 2]} highlight={1} values />
        <HeatGrid rows={['Mon']} columns={['1']} cells={[]} cell={11} ink />
        <Lanes titles={['To do']} marks={[{ state: 'todo' }]} folded={[true]}>
          <Text>Nothing</Text>
        </Lanes>
        <Pin n={1} size={18} />
        <Sentence parts={['With', { id: 'n', text: '4 agents', step: true }]} onChange={() => {}} />
      </Column>
    ),
  },
})
