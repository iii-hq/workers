/**
 * Switch turns a setting on or off. The host flips it at once and sends
 * `onChange(checked)`; keep `checked` in a signal the handler updates, or it goes back.
 */
import { Card, Column, createSignal, Divider, defineApp, Page, Scroll, Switch, Text } from '@iii-dev/native-ui'

function Root() {
  const [wifi, setWifi] = createSignal(true)
  const [sync, setSync] = createSignal(false)
  const [locked] = createSignal(true)
  return (
    <Page title="Switch">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Card gap={10}>
            <Switch label="Wi-Fi" checked={wifi()} onChange={setWifi} />
            <Divider />
            <Switch label="Sync over cellular" checked={sync()} enabled={wifi()} onChange={setSync} />
            <Divider />
            <Switch label="Managed by your organization" checked={locked()} enabled={false} />
          </Card>
          <Text role="small" tone="muted">
            {`wifi: ${wifi()}, sync: ${sync()}${wifi() ? '' : ' (disabled while Wi-Fi is off)'}`}
          </Text>
          <Text role="micro" tone="muted">
            Not taken: this one always goes back
          </Text>
          <Switch label="Stays off (no onChange that updates it)" checked={false} onChange={() => {}} />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
