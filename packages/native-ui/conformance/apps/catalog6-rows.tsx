/** Catalogue 6, data: a Diff word by word, a DataGrid with marked rows, a Chart with what is ahead, a row's reason, a patch, a clock, a muted track; and the props and members that came last. */
import {
  Button,
  Chart,
  CodeView,
  Column,
  createList,
  createSignal,
  DataGrid,
  Diff,
  defineApp,
  type GridColumn,
  Image,
  ListRow,
  Meter,
  Page,
  Steps,
  Text,
  TextField,
  Timeline,
  Timestamp,
  ValueView,
} from '@iii-dev/native-ui'

const NOW = Date.UTC(2026, 11, 18, 14, 26)
const HOUR = 3_600_000

interface Letter {
  id: string
  to: string
  template: string
}
const LETTERS: Letter[] = [
  { id: 'm1', to: 'lia@moreira.example', template: 'receipt' },
  { id: 'm2', to: 'rui@tavares.example', template: 'shipped' },
  { id: 'm3', to: 'davi@rocha.example', template: 'receipt' },
  { id: 'm4', to: 'noa@pires.example', template: 'receipt' },
]
const COLUMNS: GridColumn<Letter>[] = [
  { id: 'to', title: 'to' },
  { id: 'template', title: 'template', type: 'choice' },
]
/** The same cells, and who waits for the shop in the danger tone. */
const WAITING: GridColumn<Letter>[] = [
  { ...COLUMNS[0], tone: (l) => (l.to.startsWith('noa') ? 'danger' : null) },
  COLUMNS[1],
]

function Root() {
  const letters = createList<Letter>({ key: 'id', items: LETTERS })
  const [checked, setChecked] = createSignal<readonly (string | number)[]>(['m2'])
  const [bar, setBar] = createSignal<number>()
  return (
    <Page title="Rows">
      <Column gap={16} weight={1}>
        <Diff
          testTag="words"
          kind="words"
          role="large"
          before="warehouse-api is slow at noon."
          after="warehouse-api is slow around noon on Fridays."
        />
        <DataGrid
          testTag="grid"
          weight={1}
          source={letters}
          columns={COLUMNS}
          checked={checked()}
          onCheck={(keys) => {
            setChecked(keys)
            // Only the receipts stay in view: m2 is hidden, and still marked.
            if (keys.includes('m1')) letters.set(LETTERS.filter((l) => l.template === 'receipt'))
          }}
        />
        <DataGrid
          testTag="one"
          source={letters}
          columns={bar() === undefined ? COLUMNS : WAITING}
          checked={['m3']}
          onCheck={() => {
            /* The script keeps its own. */
          }}
        />
        <Chart
          testTag="hours"
          kind="bar"
          series={[3, 5, 4]}
          ahead={[6, 2]}
          labels={['8h', '9h', '10h', '11h', '12h']}
          selected={bar()}
          onSelect={setBar}
        />
        <Text testTag="said">{`${checked().join(' ')} / ${bar() ?? 'none'}`}</Text>
        <ListRow
          testTag="reason"
          title="Count a coupon once"
          subtitle="Mira approved, 1 check failed"
          subtitleTone={bar() === undefined ? 'danger' : 'default'}
        />
        <ListRow testTag="path" title="coupon.ts" subtitle="packages/checkout/src/coupon.ts" subtitleMono />
        <CodeView
          testTag="patch"
          language="diff"
          lineNumbers
          numbers={[null, 12, 13, 13, null, 1039]}
          onSelect={setBar}
        >
          {'@@ -12,2 +12,2 @@\n let sum = 0\n-sum -= coupon\n+sum -= once(coupon)\n@@ -1038 +1039 @@\n return sum'}
        </CodeView>
        <Timestamp testTag="clock" at={NOW - 754_000} style="elapsed" size={64} />
        <Timeline
          testTag="lanes"
          from={NOW - 6 * HOUR}
          to={NOW + 6 * HOUR}
          now
          tracks={[
            {
              id: 'digest',
              label: 'digest',
              detail: 'switched off',
              hue: 'teal',
              muted: true,
              marks: [{ id: 'f1', at: NOW - 2 * HOUR, state: 'failed' }],
            },
            { id: 'backup', label: 'backup', detail: 'failed twice', detailTone: 'danger', marks: [] },
          ]}
          nowLabel="Today"
        />
        <Text testTag="figure" size={72} role="strong">
          1,204
        </Text>
        <Image testTag="phone" src="" fit="cover" anchor="top" width={96} height={64} />
        <ListRow testTag="long" title="Count a coupon once, even when the order is split in two" titleLines={2} />
        <TextField testTag="name" role="title" placeholder="A name for it" />
        <Button testTag="approve" keys="mod+enter">
          Approve
        </Button>
        <Meter
          testTag="checks"
          values={[9, 2, 1]}
          hues={['green', 'blue', 'purple']}
          tones={['default', null, 'danger']}
        />
        <Chart
          testTag="none"
          kind="bar"
          stack="opposed"
          zeros
          series={[
            [3, 0, 0],
            [1, 2, 0],
          ]}
        />
        <Steps
          testTag="run"
          items={[
            { title: 'Build', state: 'done', end: '14:22' },
            { title: 'Test', state: 'active' },
          ]}
        />
        <ValueView
          testTag="order"
          value={{ total: 42, paid: 40 }}
          hints={[{ path: ['paid'], tone: 'danger', note: '2 short' }]}
        />
      </Column>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
