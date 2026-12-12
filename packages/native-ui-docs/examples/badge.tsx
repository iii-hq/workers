/**
 * Badge is a short label in a pill: a `variant` for a status (ok, warn,
 * alert, accent), an optional `icon`, or a named `hue` for a project or an agent.
 */
import {
  Badge,
  type BadgeVariant,
  Card,
  Column,
  defineApp,
  For,
  type Hue,
  Page,
  Row,
  Scroll,
  Text,
} from '@iii-dev/native-ui'

const VARIANTS: BadgeVariant[] = ['default', 'ok', 'warn', 'alert', 'accent']
const HUES: Hue[] = ['blue', 'purple', 'teal', 'green', 'amber', 'rose']

function Root() {
  return (
    <Page title="Badge">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            variant
          </Text>
          <Row gap={6} wrap>
            <For each={VARIANTS}>{(variant) => <Badge variant={variant}>{variant}</Badge>}</For>
          </Row>
          <Text role="micro" tone="muted">
            With an icon
          </Text>
          <Row gap={6} wrap>
            <Badge variant="ok" icon="circle-check">
              Passed
            </Badge>
            <Badge variant="warn" icon="clock">
              Queued
            </Badge>
            <Badge variant="alert" icon="circle-x">
              Failed
            </Badge>
            <Badge variant="accent" icon="git-pull-request">
              PR #1949
            </Badge>
          </Row>
          <Text role="micro" tone="muted">
            hue (catalogue 2)
          </Text>
          <Row gap={6} wrap>
            <For each={HUES}>{(hue) => <Badge hue={hue}>{hue}</Badge>}</For>
          </Row>
          <Text role="micro" tone="muted">
            In a card header
          </Text>
          <Card>
            <Row gap={8} align="center">
              <Text role="strong" weight={1}>
                image-resize 0.4.0
              </Text>
              <Badge variant="ok">released</Badge>
              <Badge hue="teal">worker</Badge>
            </Row>
          </Card>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 2, pages: { root: Root } })
