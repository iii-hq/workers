/**
 * Spacer is empty room: `size` dp of it, or, with `weight`, all the room left
 * in its Row or Column (pushing what follows to the end).
 */
import { Button, Card, Column, defineApp, Icon, Page, Row, Scroll, Spacer, Text } from '@iii-dev/native-ui'

function Root() {
  return (
    <Page title="Spacer">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            weight={1}: the button goes to the end
          </Text>
          <Card>
            <Row align="center" gap={8}>
              <Icon name="bell" />
              <Text role="strong">Notifications</Text>
              <Spacer weight={1} />
              <Button small kind="outline">
                Mark read
              </Button>
            </Row>
          </Card>
          <Text role="micro" tone="muted">
            size={24} between two groups
          </Text>
          <Card>
            <Column>
              <Text role="strong">Above</Text>
              <Text tone="muted">Then 24 dp of room</Text>
              <Spacer size={24} />
              <Text role="strong">Below</Text>
            </Column>
          </Card>
          <Text role="micro" tone="muted">
            A footer at the bottom of a Column
          </Text>
          <Card>
            <Column height={160}>
              <Text>Content at the top</Text>
              <Spacer weight={1} />
              <Text role="small" tone="muted" align="center">
                A footer, pushed down
              </Text>
            </Column>
          </Card>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
