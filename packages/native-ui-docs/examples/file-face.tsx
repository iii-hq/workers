/**
 * FileFace is what a file looks like, small. The app reads the file and
 * draws it; the page says which one it is, and how large the box is.
 */
import { Column, defineApp, FileFace, Page, Row, Text } from '@iii-dev/native-ui'

const FILES = [
  { name: 'orders.csv', size: 940, version: 'a1' },
  { name: 'palette.json', size: 120, version: 'b7' },
  { name: 'release.md', size: 2_100, version: 'c4' },
]
const fileOf = (f: (typeof FILES)[number]) => ({ fn: 'docs::read', payload: { name: f.name }, key: f.version })

const Root = () => (
  <Page title="Order 1042">
    <Column gap={12} padding={16}>
      <Text role="strong">3 files</Text>
      <Row gap={4} height={180}>
        {FILES.map((f) => (
          <Column weight={1} height={180}>
            <FileFace name={f.name} size={f.size} file={fileOf(f)} />
          </Column>
        ))}
      </Row>
    </Column>
  </Page>
)

defineApp({ catalog: 12, pages: { root: Root } })
