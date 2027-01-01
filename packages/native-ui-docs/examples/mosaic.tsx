/**
 * Mosaic is a wall of pieces of different sizes. The page gives the items
 * and the rule; the app places them, scrolls them and moves them.
 */
import {
  Band,
  Button,
  createList,
  createSignal,
  defineApp,
  FileFace,
  Mosaic,
  type MosaicRule,
  Page,
  Text,
} from '@iii-dev/native-ui'

interface Shot {
  key: string
  name: string
}
const shots = createList<Shot>({
  key: 'key',
  items: ['cart.png', 'checkout.png', 'orders.csv', 'release.md', 'paid.png', 'mug.png', 'palette.json'].map(
    (name) => ({
      key: name,
      name,
    }),
  ),
})

const WIDE: MosaicRule = {
  columns: 12,
  first: [
    [0, 0, 6, 4],
    [6, 0, 6, 2],
    [6, 2, 3, 2],
    [9, 2, 3, 2],
  ],
  rows: [
    [4, 4, 4],
    [3, 6, 3],
  ],
  high: 2,
  row: { of: 7, min: 80 },
}
const NARROW: MosaicRule = { columns: 2, first: [[0, 0, 2, 2]], rows: [[1, 1]], high: 1, row: { ratio: 1 }, gap: 3 }

const Root = () => {
  const [lead, setLead] = createSignal<string | null>(null)
  const [opened, setOpened] = createSignal<string | null>(null)
  return (
    <Page title={opened() ?? 'Files'}>
      <Mosaic
        source={shots}
        wide={WIDE}
        narrow={NARROW}
        lead={lead()}
        arrived={{ one: '1 new file', many: '{n} new files' }}
        onSelect={(key) => setLead(String(key))}
        onOpen={(key) => setOpened(String(key))}
        piece={(row) => <FileFace name={row.name} />}
        label={(row) => (
          <Band ground="black" alignSelf="start" padding={[10, 14, 10, 14]}>
            <Text role="strong" text={row.name} maxLines={1} />
          </Band>
        )}
        actions={() => (
          <Band ground="black" padding={6}>
            <Button kind="ghost" small onPress={(s: Shot) => setOpened(s.name)}>
              Open
            </Button>
          </Band>
        )}
      />
    </Page>
  )
}

defineApp({ catalog: 12, pages: { root: Root } })
