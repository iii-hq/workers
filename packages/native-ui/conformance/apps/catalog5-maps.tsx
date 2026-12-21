/**
 * Catalogue 5, shares and flows: a Treemap (a tap selects, opening goes
 * inside) and a Flow of three columns.
 */
import { Column, createSignal, defineApp, Flow, Page, Text, Treemap, type TreemapItem } from '@iii-dev/native-ui'

const SCOPES: TreemapItem[] = [
  { id: 'orders', label: 'orders', detail: '214 keys, 96 writes/h', value: 420_000, heat: 1 },
  { id: 'sessions', label: 'sessions', detail: '1,204 keys', value: 260_000, heat: 0.4 },
  { id: 'cron', label: 'cron', value: 9_000, heat: 0, hue: 'amber' },
  { id: 'empty', label: 'empty', value: 0 },
]
const ORDERS: TreemapItem[] = [
  { id: 'order_1042', label: 'order_1042', value: 2100 },
  { id: 'order_1041', label: 'order_1041', value: 1900 },
]

function Root() {
  const [inside, setInside] = createSignal<string>()
  const [tile, setTile] = createSignal<string>()
  const [node, setNode] = createSignal<string>()
  return (
    <Page title="Maps">
      <Column gap={16} padding={16}>
        <Treemap
          testTag="space"
          height={220}
          hue="purple"
          items={inside() ? ORDERS : SCOPES}
          selected={tile()}
          onSelect={setTile}
          onOpen={(id) => {
            setInside(id)
            setTile(undefined)
          }}
        />
        <Flow
          testTag="flow"
          titles={['Who writes', 'Scopes', 'Who listens']}
          columns={[
            [
              { id: 'w:orders-api', label: 'orders-api', detail: '96 writes/h' },
              { id: 'w:cron', label: 'cron' },
            ],
            [
              { id: 's:orders', label: 'orders' },
              { id: 's:cron', label: 'cron' },
            ],
            [{ id: 'l:mailer', label: 'mailer', detail: 'mailer::on-order' }],
          ]}
          links={[
            { from: 'w:orders-api', to: 's:orders', value: 96, hue: 'blue' },
            { from: 'w:cron', to: 's:cron', value: 4 },
            { from: 's:orders', to: 'l:mailer', value: 90, hue: 'blue' },
          ]}
          selected={node()}
          onSelect={setNode}
        />
        <Text testTag="last">{`${inside() ?? 'all'} ${tile() ?? '-'} ${node() ?? '-'}`}</Text>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
