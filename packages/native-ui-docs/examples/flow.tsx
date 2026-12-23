/**
 * Flow joins two or three columns of nodes with ribbons as wide as their
 * `value`. Selecting a node lights its own links; in a narrow window it shows
 * one node at a time, with what comes in and what goes out.
 */
import { Column, createSignal, defineApp, Flow, Page, Scroll } from '@iii-dev/native-ui'

function Root() {
  const [node, setNode] = createSignal<string | null>('s:orders')
  return (
    <Page title="Flow">
      <Scroll weight={1}>
        <Column padding={16}>
          <Flow
            titles={['Who writes', 'Scopes', 'Who listens']}
            selected={node()}
            onSelect={(id) => setNode((n) => (n === id ? null : id))}
            columns={[
              [
                { id: 'w:checkout', label: 'checkout', detail: '61 writes/h' },
                { id: 'w:payments', label: 'payments', detail: '35 writes/h' },
                { id: 'w:auth', label: 'auth', detail: '40 writes/h' },
              ],
              [
                { id: 's:orders', label: 'orders' },
                { id: 's:sessions', label: 'sessions' },
              ],
              [
                { id: 'l:receipt', label: 'mailer::receipt' },
                { id: 'l:pick', label: 'warehouse::pick' },
              ],
            ]}
            links={[
              { from: 'w:checkout', to: 's:orders', value: 61, hue: 'blue' },
              { from: 'w:payments', to: 's:orders', value: 35, hue: 'blue' },
              { from: 'w:auth', to: 's:sessions', value: 40 },
              { from: 's:orders', to: 'l:receipt', value: 58, hue: 'teal' },
              { from: 's:orders', to: 'l:pick', value: 38, hue: 'teal' },
            ]}
          />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
