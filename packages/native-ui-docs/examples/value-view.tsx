/**
 * ValueView draws any JSON value as a form. With `editable`, each scalar is
 * edited in its own type and `onEdit(path, value)` gives the change, which
 * `withValueAt` applies; against a `base`, what changed is marked. `hints`
 * say what JSON can't: a choice, a time, decimals.
 */
import { Button, Column, createSignal, defineApp, Page, Scroll, ValueView, withValueAt } from '@iii-dev/native-ui'

const SAVED = {
  status: 'paid',
  total: 189.9,
  gift: true,
  paid_at: 1797603960000,
  coupon: null,
  customer: { name: 'Ana Lima', city: 'Recife' },
  items: [
    { sku: 'MUG-01', qty: 2, price: 24.95 },
    { sku: 'TEE-07', qty: 1, price: 140 },
  ],
}

function Root() {
  const [draft, setDraft] = createSignal(SAVED)
  return (
    <Page title="ValueView">
      <Scroll weight={1}>
        <Column gap={14} padding={16}>
          <ValueView
            value={draft()}
            base={SAVED}
            editable
            expanded={[['customer']]}
            hints={[
              {
                path: ['status'],
                options: [{ value: 'pending', hue: 'amber' }, { value: 'paid', hue: 'green' }, 'shipped'],
              },
              { path: ['paid_at'], kind: 'time' },
              { path: ['coupon'], kind: 'text' },
              { path: ['items', null, 'price'], decimals: 2 },
            ]}
            onEdit={(path, value) => setDraft((d) => withValueAt(d, path, value))}
          />
          <Button kind="outline" onPress={() => setDraft(SAVED)}>
            Discard
          </Button>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
