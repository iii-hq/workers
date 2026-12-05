/**
 * Segmented picks one of a few `options` (with optional `icons`). Like Switch,
 * the host shows the pick at once: keep `selected` in a signal that `onSelect` updates.
 */
import { Card, Column, createSignal, defineApp, Page, Scroll, Segmented, Text } from '@iii-dev/native-ui'

const RANGES = ['1h', '24h', '7d', '30d']

function Root() {
  const [range, setRange] = createSignal(1)
  const [view, setView] = createSignal(0)
  const [theme, setTheme] = createSignal(2)
  return (
    <Page title="Segmented">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            Text options
          </Text>
          <Segmented options={RANGES} selected={range()} onSelect={setRange} />
          <Text role="small" tone="muted">{`Showing the last ${RANGES[range()]}`}</Text>
          <Text role="micro" tone="muted">
            With icons
          </Text>
          <Segmented
            options={['List', 'Board', 'Chart']}
            icons={['list', 'kanban', 'chart-line']}
            selected={view()}
            onSelect={setView}
          />
          <Text role="micro" tone="muted">
            compact
          </Text>
          <Card>
            <Segmented
              compact
              options={['Light', 'Dark', 'System']}
              icons={['sun', 'moon', 'contrast']}
              selected={theme()}
              onSelect={setTheme}
            />
          </Card>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
