/**
 * With `checked`, each row of a DataGrid has a box: a tap on it marks, a tap
 * elsewhere picks the row as before. `onCheck(keys)` has every key marked, also
 * those a filter hides: keep them and give them back.
 */
import {
  Button,
  Chip,
  createEffect,
  createList,
  createSignal,
  DataGrid,
  defineApp,
  type GridColumn,
  iii,
  Page,
  Row,
} from '@iii-dev/native-ui'

interface Letter {
  key: string
  template: 'receipt' | 'reset'
  to: string
  why: string
}

const LETTERS: Letter[] = Array.from({ length: 24 }, (_, i) => ({
  key: `m${i + 1}`,
  template: i % 3 === 1 ? 'reset' : 'receipt',
  to: `client-${i + 1}@acme.test`,
  why: i % 4 === 0 ? 'mailbox full' : 'the server answered 421',
}))

const COLUMNS: GridColumn<Letter>[] = [
  { id: 'to', title: 'to', width: 200 },
  { id: 'template', title: 'template' },
  { id: 'why', title: 'why it gave up' },
]

function Root() {
  const rows = createList<Letter>({ key: 'key' })
  const [checked, setChecked] = createSignal<readonly (string | number)[]>([])
  const [reset, setReset] = createSignal(false)
  createEffect(() => rows.set(LETTERS.filter((l) => !reset() || l.template === 'reset')))
  const putBack = () => {
    void iii.ui.toast(`${checked().length} go again`, 'success')
    setChecked([])
  }
  return (
    <Page
      title="Gave up"
      bottom={
        <Row padding={[8, 16]}>
          <Button weight={1} kind="primary" enabled={checked().length > 0} onPress={putBack}>
            {checked().length ? `Try ${checked().length} again` : 'Try again'}
          </Button>
        </Row>
      }
    >
      <Row padding={[8, 16]}>
        <Chip selected={reset()} onPress={() => setReset(!reset())}>
          Only resets
        </Chip>
      </Row>
      <DataGrid weight={1} source={rows} columns={COLUMNS} checked={checked()} onCheck={setChecked} />
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
