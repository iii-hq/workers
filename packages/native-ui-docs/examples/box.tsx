/**
 * Box stacks its children on top of each other and places them with
 * `contentAlign` (nine positions): a badge over a corner, a spinner over content.
 */
import {
  Badge,
  Box,
  type BoxAlign,
  Card,
  Chip,
  Column,
  createSignal,
  defineApp,
  For,
  Icon,
  Page,
  Row,
  Scroll,
  Spinner,
  Text,
} from '@iii-dev/native-ui'

const POSITIONS: BoxAlign[] = [
  'topStart',
  'topCenter',
  'topEnd',
  'centerStart',
  'center',
  'centerEnd',
  'bottomStart',
  'bottomCenter',
  'bottomEnd',
]

function Root() {
  const [position, setPosition] = createSignal<BoxAlign>('topEnd')
  return (
    <Page title="Box">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            contentAlign
          </Text>
          <Row gap={6} wrap>
            <For each={POSITIONS}>
              {(p) => (
                <Chip selected={position() === p} onPress={() => setPosition(p)}>
                  {p}
                </Chip>
              )}
            </For>
          </Row>
          <Card>
            <Box height={140} contentAlign={position()}>
              <Badge variant="accent" icon="star">
                {position()}
              </Badge>
            </Box>
          </Card>
          <Text role="micro" tone="muted">
            Layers: an icon with a spinner over it
          </Text>
          <Row gap={16} align="center">
            <Box width={48} height={48} contentAlign="center">
              <Icon name="cloud-upload" size={24} tone="muted" />
              <Spinner size={44} tone="accent" />
            </Box>
            <Text tone="secondary">Uploading the bundle…</Text>
          </Row>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
