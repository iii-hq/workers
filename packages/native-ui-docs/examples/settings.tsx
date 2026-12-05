/**
 * A settings page: rows with Switches and a Segmented, a TextField, values
 * kept in `iii.storage`, and a reset behind a destructive `iii.ui.confirm`.
 */
import {
  Card,
  Column,
  createStore,
  Divider,
  defineApp,
  iii,
  ListRow,
  onMount,
  Page,
  Row,
  Scroll,
  Segmented,
  Switch,
  Text,
  TextField,
} from '@iii-dev/native-ui'

/** A type alias, not an interface: storage takes JSON values. */
type Settings = {
  name: string
  notifications: boolean
  sounds: boolean
  density: number
  telemetry: boolean
}

const DEFAULTS: Settings = { name: 'Ada', notifications: true, sounds: false, density: 1, telemetry: true }
const KEY = 'settings'

function Root() {
  const [settings, setSettings] = createStore<Settings>({ ...DEFAULTS })
  onMount(async () => {
    const saved = await iii.storage.get<Settings>(KEY)
    if (saved) setSettings({ ...DEFAULTS, ...saved })
  })
  const change = <K extends keyof Settings>(key: K, value: Settings[K]) => {
    setSettings(key, value)
    void iii.storage.set(KEY, { ...settings })
  }
  const reset = async () => {
    const ok = await iii.ui.confirm({
      title: 'Reset all settings?',
      message: 'Your name and every switch go back to their defaults.',
      confirm: 'Reset',
      destructive: true,
    })
    if (!ok) return
    setSettings({ ...DEFAULTS })
    await iii.storage.remove(KEY)
    iii.ui.toast('Settings reset', 'success')
  }
  return (
    <Page title="Settings">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            Profile
          </Text>
          <TextField
            label="Display name"
            leadingIcon="user"
            value={settings.name}
            onChange={(name) => change('name', name)}
          />
          <Text role="micro" tone="muted">
            Notifications
          </Text>
          <Card padding={0}>
            <ListRow
              icon="bell"
              title="Push notifications"
              subtitle="When an agent asks a question"
              trailing={<Switch checked={settings.notifications} onChange={(on) => change('notifications', on)} />}
            />
            <Divider inset={48} />
            <ListRow
              icon="volume-2"
              title="Sounds"
              enabled={settings.notifications}
              trailing={
                <Switch
                  checked={settings.sounds}
                  enabled={settings.notifications}
                  onChange={(on) => change('sounds', on)}
                />
              }
            />
          </Card>
          <Text role="micro" tone="muted">
            Appearance
          </Text>
          <Card gap={8}>
            <Row align="center" gap={8}>
              <Text weight={1}>Density</Text>
              <Segmented
                compact
                options={['Compact', 'Normal', 'Roomy']}
                selected={settings.density}
                onSelect={(i) => change('density', i)}
              />
            </Row>
            <Text role="small" tone="muted">
              {`This device: ${iii.env.platform}, ${iii.env.theme} theme, ${iii.env.locale}`}
            </Text>
          </Card>
          <Text role="micro" tone="muted">
            Privacy
          </Text>
          <Card padding={0}>
            <ListRow
              icon="activity"
              title="Share usage data"
              trailing={<Switch checked={settings.telemetry} onChange={(on) => change('telemetry', on)} />}
            />
            <Divider inset={48} />
            <ListRow icon="rotate-ccw" title="Reset settings" tone="danger" onPress={() => void reset()} />
          </Card>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
