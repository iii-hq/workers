/**
 * Button runs an action on `onPress` (and `onLongPress`). `kind` sets its
 * weight on the page; `loading` swaps the icon for a spinner while the work runs.
 */
import { Button, Card, Column, createSignal, defineApp, Page, Row, Scroll, Text } from '@iii-dev/native-ui'

function Root() {
  const [count, setCount] = createSignal(0)
  const [saving, setSaving] = createSignal(false)
  const [held, setHeld] = createSignal(false)
  const save = () => {
    setSaving(true)
    setTimeout(() => setSaving(false), 1200)
  }
  return (
    <Page title="Button">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Card gap={10}>
            <Text role="heading">{`Pressed ${count()} times`}</Text>
            <Row gap={8}>
              <Button testTag="press-me" kind="primary" icon="plus" onPress={() => setCount(count() + 1)}>
                Press me
              </Button>
              <Button kind="ghost" enabled={count() > 0} onPress={() => setCount(0)}>
                Reset
              </Button>
            </Row>
          </Card>
          <Text role="micro" tone="muted">
            loading
          </Text>
          <Button icon="save" loading={saving()} onPress={save}>
            {saving() ? 'Saving…' : 'Save'}
          </Button>
          <Text role="micro" tone="muted">
            icon and trailingIcon
          </Text>
          <Row gap={8} wrap>
            <Button kind="outline" icon="git-branch">
              Branch
            </Button>
            <Button kind="outline" trailingIcon="external-link">
              Open in browser
            </Button>
          </Row>
          <Text role="micro" tone="muted">
            onLongPress
          </Text>
          <Button kind="soft" onLongPress={() => setHeld(!held())}>
            {held() ? 'Held! Hold again' : 'Press and hold'}
          </Button>
          <Text role="micro" tone="muted">
            small and disabled
          </Text>
          <Row gap={8} wrap align="center">
            <Button small kind="primary">
              Small
            </Button>
            <Button small kind="outline" icon="copy">
              Copy
            </Button>
            <Button enabled={false}>Disabled</Button>
          </Row>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
