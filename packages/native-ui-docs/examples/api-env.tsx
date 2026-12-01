/**
 * `iii.env` is the environment now (window class, theme, platform, locale…),
 * reactive in JSX; `iii.onEnv` hears each change. Switch the preview's theme or width to see it.
 */
import {
  Card,
  Column,
  createSignal,
  Divider,
  defineApp,
  type Env,
  For,
  iii,
  onCleanup,
  Page,
  Row,
  Scroll,
  Text,
} from '@iii-dev/native-ui'

const FIELDS: (keyof Env)[] = ['windowClass', 'theme', 'platform', 'posture', 'locale', 'visible', 'online']

function Root() {
  const [changes, setChanges] = createSignal<string[]>([])
  const off = iii.onEnv((env, changed) => {
    const line = changed.map((k) => `${k} → ${String(env[k])}`).join(', ')
    setChanges([line, ...changes()].slice(0, 6))
  })
  onCleanup(off)
  return (
    <Page title="iii.env" subtitle={iii.env.windowClass === 'wide' ? 'A wide window' : 'A compact window'}>
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Card gap={6}>
            <For each={FIELDS}>
              {(field) => (
                <Row gap={8}>
                  <Text role="id" tone="muted" weight={1}>
                    {field}
                  </Text>
                  <Text role="id">{String(iii.env[field])}</Text>
                </Row>
              )}
            </For>
          </Card>
          <Text role="micro" tone="muted">
            onEnv
          </Text>
          <Card gap={6}>
            <For each={changes()} fallback={<Text tone="muted">No change yet</Text>}>
              {(line, i) => (
                <>
                  {i() > 0 ? <Divider /> : null}
                  <Text role="small">{line}</Text>
                </>
              )}
            </For>
          </Card>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
