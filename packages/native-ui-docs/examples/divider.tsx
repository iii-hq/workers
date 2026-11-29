/**
 * Divider is a hairline: across a Column, or `vertical` in a Row (give the
 * Row a height). `inset` leaves room at the start, past an icon.
 */
import { Card, Column, Divider, defineApp, ListRow, Page, Row, Scroll, Text } from '@iii-dev/native-ui'

function Root() {
  return (
    <Page title="Divider">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            Between sections
          </Text>
          <Text>First section</Text>
          <Divider />
          <Text>Second section</Text>
          <Text role="micro" tone="muted">
            {'inset={48}: lined up with the text, past the icons'}
          </Text>
          <Card padding={0}>
            <ListRow icon="user" title="Account" chevron />
            <Divider inset={48} />
            <ListRow icon="bell" title="Notifications" chevron />
            <Divider inset={48} />
            <ListRow icon="shield" title="Privacy" chevron />
          </Card>
          <Text role="micro" tone="muted">
            vertical, in a Row
          </Text>
          <Card>
            <Row height={40} gap={12} align="center">
              <Column weight={1} align="center">
                <Text role="heading">128</Text>
                <Text role="small" tone="muted">
                  runs
                </Text>
              </Column>
              <Divider vertical />
              <Column weight={1} align="center">
                <Text role="heading">97%</Text>
                <Text role="small" tone="muted">
                  passed
                </Text>
              </Column>
              <Divider vertical />
              <Column weight={1} align="center">
                <Text role="heading">4m</Text>
                <Text role="small" tone="muted">
                  median
                </Text>
              </Column>
            </Row>
          </Card>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
