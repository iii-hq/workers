/**
 * Catalogue 5, values: a ValueView that edits a document against what it was
 * (switch, choice, number, time, text, a null with a hint, an object and a
 * list), one whose app takes no edit, values that only a box can carry (the
 * JSON null, an object with a `$item` key, one nested past
 * limits.maxValueDepth), and Diffs of each kind. The `saved` Text has the
 * draft as JSON.
 */
import {
  Button,
  Column,
  createSignal,
  Diff,
  defineApp,
  type JsonValue,
  Page,
  Scroll,
  Text,
  ValueView,
  withValueAt,
} from '@iii-dev/native-ui'

const ORDER: JsonValue = {
  status: 'shipped',
  total: 189.9,
  paid: true,
  updated_at: 1797603606000,
  note: null,
  customer: { name: 'Ana Lima', city: 'Recife' },
  items: [
    { sku: 'MUG-01', qty: 2, gift: false },
    { sku: 'TEE-07', qty: 1, gift: true },
  ],
  'tax.rate': 0.17,
}

const BEFORE = withValueAt(withValueAt(ORDER, ['status'], 'packed'), ['items', 0, 'qty'], 1)

/** 40 lists, one inside the other. */
const deep = (): JsonValue => {
  let v: JsonValue = 'the end'
  for (let i = 0; i < 40; i++) v = [v]
  return v
}

function Root() {
  const [draft, setDraft] = createSignal<JsonValue>(ORDER)
  const [last, setLast] = createSignal('')
  return (
    <Page title="Values">
      <Scroll weight={1}>
        <Column gap={16} padding={16}>
          <ValueView
            testTag="editor"
            value={draft()}
            base={BEFORE}
            editable
            hints={[
              {
                path: ['status'],
                options: ['packed', { value: 'shipped', label: 'Shipped', hue: 'green' }],
                note: 'one of 2',
              },
              { path: ['updated_at'], kind: 'time' },
              { path: ['note'], kind: 'text' },
              { path: ['items', null, 'qty'], decimals: 0 },
            ]}
            expanded={[['customer'], ['items'], ['items', 0]]}
            onEdit={(path, value) => {
              setDraft((d) => withValueAt(d, path, value))
              setLast(`${JSON.stringify(path)} ${JSON.stringify(value)}`)
            }}
          />
          <ValueView testTag="stubborn" value={{ on: false }} editable onEdit={() => {}} />
          <ValueView testTag="null" value={null} />
          <ValueView testTag="binding" value={{ $item: 'not a binding' }} dense />
          <ValueView testTag="deep" value={deep()} />
          <Diff testTag="inline" before={BEFORE} after={draft()} />
          <Diff testTag="block" before={BEFORE} after={draft()} kind="block" path={['items']} max={0} />
          <Diff testTag="created" after={null} />
          <Diff testTag="deleted" before={{ id: 'sess_84f2' }} />
          <Button testTag="reset" onPress={() => setDraft(BEFORE)}>
            Reset
          </Button>
          <Text testTag="last">{last()}</Text>
          <Text testTag="saved" role="codeSmall">
            {JSON.stringify(draft())}
          </Text>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
