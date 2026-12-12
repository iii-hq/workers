/**
 * Meter is one bar split into colored segments: `values` out of `max` (or of
 * their sum), with `labels` and an optional `legend` row under it.
 */
import { Card, Column, createSignal, defineApp, Meter, Page, Scroll, Switch, Text } from '@iii-dev/native-ui'

function Root() {
  const [legend, setLegend] = createSignal(true)
  return (
    <Page title="Meter">
      <Scroll weight={1}>
        <Column gap={14} padding={16}>
          <Switch label="legend" checked={legend()} onChange={setLegend} />
          <Text role="micro" tone="muted">
            Disk: 71 of 100 GB (max={100})
          </Text>
          <Card>
            <Meter values={[38, 21, 12]} labels={['Worktrees', 'Logs', 'Cache']} max={100} legend={legend()} />
          </Card>
          <Text role="micro" tone="muted">
            Tests: the whole bar (no max), named hues, thickness={14}
          </Text>
          <Card>
            <Meter
              values={[412, 9, 3]}
              hues={['green', 'amber', 'rose']}
              labels={['Passed', 'Flaky', 'Failed']}
              thickness={14}
              legend={legend()}
            />
          </Card>
          <Text role="micro" tone="muted">
            Context window of an agent
          </Text>
          <Card>
            <Meter
              values={[12, 48, 30]}
              hues={['purple', 'blue', 'teal']}
              labels={['System', 'Messages', 'Tools']}
              max={200}
              thickness={6}
              legend={legend()}
            />
          </Card>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root } })
