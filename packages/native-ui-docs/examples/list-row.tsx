/**
 * ListRow is the standard row: an `icon` or a `leading` node, a `title` and a
 * `subtitle`, and a `trailing` node or a `chevron`. In a List, it is usually the template.
 */
import {
  Badge,
  Card,
  Column,
  createSignal,
  Divider,
  defineApp,
  ListRow,
  Page,
  Scroll,
  StatusDot,
  Switch,
  Text,
} from '@iii-dev/native-ui'

function Root() {
  const [picked, setPicked] = createSignal('engine')
  const [beta, setBeta] = createSignal(false)
  return (
    <Page title="ListRow">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            selected, chevron, onPress
          </Text>
          <Card padding={0}>
            <ListRow
              icon="server"
              title="Engine"
              subtitle="ws://localhost:49134"
              subtitleMono
              chevron
              selected={picked() === 'engine'}
              onPress={() => setPicked('engine')}
            />
            <Divider inset={48} />
            <ListRow
              icon="boxes"
              title="Workers"
              subtitle="14 running"
              chevron
              selected={picked() === 'workers'}
              onPress={() => setPicked('workers')}
            />
            <Divider inset={48} />
            <ListRow icon="key-round" title="Secrets" subtitle="Needs an admin" chevron enabled={false} />
          </Card>
          <Text role="micro" tone="muted">
            leading and trailing slots
          </Text>
          <Card padding={0}>
            <ListRow
              title="image-resize"
              subtitle="0.4.0 · updated today"
              leading={<StatusDot tone="ok" />}
              trailing={<Badge variant="ok">live</Badge>}
            />
            <Divider inset={16} />
            <ListRow
              title="Beta features"
              subtitle="Try the catalogue 3 pieces"
              icon="flask-conical"
              trailing={<Switch checked={beta()} onChange={setBeta} />}
            />
            <Divider inset={16} />
            <ListRow
              title="Delete the project"
              icon="trash-2"
              tone="danger"
              onPress={() => setPicked('delete')}
              selected={picked() === 'delete'}
            />
          </Card>
          <Text role="small" tone="muted">{`Picked: ${picked()}, beta: ${beta()}`}</Text>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
