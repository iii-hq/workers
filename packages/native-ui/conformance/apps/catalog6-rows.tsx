/** Catalogue 6, data: a Diff word by word, a DataGrid with marked rows, a Chart with what is ahead, a row's reason. */
import {
  Chart,
  Column,
  createList,
  createSignal,
  DataGrid,
  Diff,
  defineApp,
  type GridColumn,
  ListRow,
  Page,
  Text,
} from '@iii-dev/native-ui'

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
          columns={COLUMNS}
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
      </Column>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
