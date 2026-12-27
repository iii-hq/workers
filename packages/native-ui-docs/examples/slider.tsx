/**
 * Slider picks a number on a track. `onChange` follows the finger (show it),
 * `onCommit` comes once when it lets go (save there). `marks` and a `step`
 * make it pick among versions.
 */
import { Column, createSignal, defineApp, Page, Row, Scroll, Slider, Text } from '@iii-dev/native-ui'

const VERSIONS = ['Mon 09:02', 'Mon 17:40', 'Tue 08:15', 'Wed 11:30', 'Thu 10:05', 'now']

function Root() {
  const [shown, setShown] = createSignal(25)
  const [saved, setSaved] = createSignal(25)
  const [version, setVersion] = createSignal(VERSIONS.length - 1)
  return (
    <Page title="Slider">
      <Scroll weight={1}>
        <Column gap={14} padding={16}>
          <Text role="micro" tone="muted">
            Rollout: shows while it moves, saves when it stops
          </Text>
          <Row gap={12} align="center">
            <Slider
              weight={1}
              a11yLabel="Rollout"
              value={shown()}
              step={5}
              hue="teal"
              onChange={setShown}
              onCommit={setSaved}
            />
            <Text role="code" width={48} align="end">{`${shown()}%`}</Text>
          </Row>
          <Text role="small" tone="muted">{`Saved: ${saved()}%`}</Text>
          <Text role="micro" tone="muted">
            Back in time: a mark per version
          </Text>
          <Slider
            a11yLabel="Version"
            value={version()}
            max={VERSIONS.length - 1}
            step={1}
            marks={VERSIONS.map((_, i) => i)}
            label={VERSIONS[version()]}
            onChange={setVersion}
          />
          <Text role="micro" tone="muted">
            To read (nobody listens), and disabled
          </Text>
          <Slider value={60} hue="green" />
          <Slider value={40} enabled={false} onCommit={() => {}} />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
