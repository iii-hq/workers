/**
 * StatusPanel is a banner about the page's state: a `variant` (info, success,
 * warn, alert), a `headline`, a `detail`, and an optional button in its `action` slot.
 */
import { Button, Column, createSignal, defineApp, Page, Scroll, Show, StatusPanel } from '@iii-dev/native-ui'

function Root() {
  const [retries, setRetries] = createSignal(0)
  const [dismissed, setDismissed] = createSignal(false)
  return (
    <Page title="StatusPanel">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <StatusPanel
            variant="info"
            icon="info"
            headline="A new version is available"
            detail="native-ui 0.4 adds the catalogue 3 pieces."
          />
          <StatusPanel variant="success" headline="Deployed" detail="3 workers updated in 42 s." />
          <Show when={!dismissed()}>
            <StatusPanel
              variant="warn"
              headline="The engine is slow to answer"
              detail="Calls take more than 2 s."
              action={
                <Button small kind="ghost" onPress={() => setDismissed(true)}>
                  Dismiss
                </Button>
              }
            />
          </Show>
          <StatusPanel
            variant="alert"
            headline="Disconnected"
            detail={
              retries() ? `Tried ${retries()} times. The engine is not reachable.` : 'The engine is not reachable.'
            }
            action={
              <Button small kind="outline" icon="refresh-cw" onPress={() => setRetries(retries() + 1)}>
                Retry
              </Button>
            }
          />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
