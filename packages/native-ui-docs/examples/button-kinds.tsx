/**
 * Every Button kind: regular, small, with an icon and disabled. primary for
 * the page's main action, destructive for one that deletes, ghost and soft for quiet ones.
 */
import { Button, type ButtonKind, Column, Divider, defineApp, For, Page, Row, Scroll, Text } from '@iii-dev/native-ui'

const KINDS: ButtonKind[] = ['primary', 'secondary', 'outline', 'soft', 'ghost', 'destructive']

function Root() {
  return (
    <Page title="Button kinds">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <For each={KINDS}>
            {(kind) => (
              <Column gap={6}>
                <Text role="micro" tone="muted">
                  {kind}
                </Text>
                <Row gap={8} wrap align="center">
                  <Button kind={kind}>Button</Button>
                  <Button kind={kind} icon={kind === 'destructive' ? 'trash-2' : 'check'}>
                    Icon
                  </Button>
                  <Button kind={kind} small>
                    Small
                  </Button>
                  <Button kind={kind} enabled={false}>
                    Disabled
                  </Button>
                </Row>
                <Divider />
              </Column>
            )}
          </For>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
