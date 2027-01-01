/**
 * Crew draws an i for each thing: there when it is done, an outline when it
 * is to come. With labels it names each one; with an axis they stand on a
 * line with its hours.
 */
import { Column, Crew, defineApp, Page, Text } from '@iii-dev/native-ui'

const checks = [
  { label: 'Build', state: 'done' },
  { label: 'Unit tests', state: 'done' },
  { label: 'Lint', state: 'failed' },
  { label: 'Preview', state: 'active' },
]
const runs = Array.from({ length: 12 }, (_, i) => ({ state: i < 7 ? 'done' : i === 7 ? 'active' : 'pending' }))

const Root = () => (
  <Page title="Release 12">
    <Column gap={24} padding={16}>
      <Column gap={12}>
        <Text role="strong">2 of 4 checks passed, 1 failed</Text>
        <Crew label="2 of 4 checks passed, 1 failed" items={checks} />
      </Column>
      <Column gap={12}>
        <Text role="strong">Every 2 hours, 7 of 12 ran today</Text>
        <Crew label="7 of 12 ran today" items={runs} size={20} axis={['00:00', '06:00', '12:00', '18:00', '24:00']} />
      </Column>
    </Column>
  </Page>
)

defineApp({ catalog: 10, pages: { root: Root } })
