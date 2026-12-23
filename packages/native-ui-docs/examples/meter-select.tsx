/**
 * Catalogue 5: a Meter's segment can be tapped. `onSelect(index)` comes also
 * for the segment already selected, so the script decides whether that takes
 * the filter off; `selected` keeps its colour and dims the others.
 */
import { Column, createSignal, defineApp, Meter, Page, Text } from '@iii-dev/native-ui'

const STATUSES = ['paid', 'shipped', 'pending', 'refunded']
const COUNTS = [121, 47, 38, 8]

function Root() {
  const [part, setPart] = createSignal<number | null>(null)
  return (
    <Page title="Meter to tap">
      <Column gap={12} padding={16}>
        <Meter
          thickness={22}
          values={COUNTS}
          labels={STATUSES}
          hues={['green', 'blue', 'amber', 'rose']}
          legend
          selected={part()}
          onSelect={(i) => setPart((p) => (p === i ? null : i))}
        />
        <Text role="small" tone="muted">
          {part() === null ? 'All 214 orders' : `${STATUSES[part() ?? 0]}: ${COUNTS[part() ?? 0]} of 214`}
        </Text>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
