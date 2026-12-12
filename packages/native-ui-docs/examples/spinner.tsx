/**
 * Spinner shows work of unknown length, at a `size` and in a `tone`. For work
 * on a button, prefer the Button's own `loading`.
 */
import {
  Button,
  Card,
  Column,
  createSignal,
  defineApp,
  For,
  Page,
  Row,
  Scroll,
  Show,
  Spinner,
  Text,
  type Tone,
} from '@iii-dev/native-ui'

const TONES: Tone[] = ['default', 'muted', 'accent', 'success', 'warning', 'danger']

function Root() {
  const [syncing, setSyncing] = createSignal(false)
  const sync = () => {
    setSyncing(true)
    setTimeout(() => setSyncing(false), 2000)
  }
  return (
    <Page title="Spinner">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            size: 12, 16, 20 (default), 28
          </Text>
          <Row gap={16} align="center">
            <For each={[12, 16, 20, 28]}>{(size) => <Spinner size={size} />}</For>
          </Row>
          <Text role="micro" tone="muted">
            tone
          </Text>
          <Row gap={16} align="center">
            <For each={TONES}>{(tone) => <Spinner tone={tone} />}</For>
          </Row>
          <Text role="micro" tone="muted">
            While something runs
          </Text>
          <Card>
            <Row gap={10} align="center">
              <Show when={syncing()} fallback={<Text weight={1}>Up to date</Text>}>
                <Spinner size={16} tone="accent" />
                <Text weight={1} tone="secondary">
                  Syncing 3 workers…
                </Text>
              </Show>
              <Button small kind="outline" enabled={!syncing()} onPress={sync}>
                Sync
              </Button>
            </Row>
          </Card>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
