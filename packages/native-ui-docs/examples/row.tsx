/**
 * Row lays its children side by side. A child with `weight` takes the space
 * left; `align` places them across, `justify` along, and `wrap` breaks the line.
 */
import {
  Badge,
  Button,
  Card,
  Chip,
  Column,
  type CrossAlign,
  createSignal,
  defineApp,
  For,
  Icon,
  Page,
  Row,
  Scroll,
  Segmented,
  Switch,
  Text,
} from '@iii-dev/native-ui'

const ALIGN: CrossAlign[] = ['start', 'center', 'end', 'stretch']
const TAGS = ['layout', 'row', 'wrap', 'gap', 'weight', 'align', 'justify', 'padding', 'chips']

function Root() {
  const [align, setAlign] = createSignal(1)
  const [wrap, setWrap] = createSignal(true)
  return (
    <Page title="Row">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            weight: the middle child takes the rest
          </Text>
          <Card>
            <Row gap={8} align="center">
              <Icon name="git-branch" tone="muted" />
              <Text weight={1} maxLines={1}>
                feat/native-ui-docs
              </Text>
              <Badge variant="ok">clean</Badge>
            </Row>
          </Card>
          <Text role="micro" tone="muted">
            align
          </Text>
          <Segmented options={ALIGN} selected={align()} onSelect={setAlign} compact />
          <Card>
            <Row gap={12} height={72} align={ALIGN[align()]}>
              <Text role="display">Aa</Text>
              <Text>body</Text>
              <Text role="small" tone="muted">
                small
              </Text>
            </Row>
          </Card>
          <Text role="micro" tone="muted">
            justify="spaceBetween"
          </Text>
          <Card>
            <Row justify="spaceBetween" align="center">
              <Button kind="ghost" small icon="chevron-left">
                Back
              </Button>
              <Text role="smallStrong">2 of 5</Text>
              <Button kind="ghost" small trailingIcon="chevron-right">
                Next
              </Button>
            </Row>
          </Card>
          <Switch label="wrap" checked={wrap()} onChange={setWrap} />
          <Row gap={6} wrap={wrap()}>
            <For each={TAGS}>{(tag) => <Chip>{tag}</Chip>}</For>
          </Row>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
