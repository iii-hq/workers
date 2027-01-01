/**
 * Band is a Column in the worker's own colour, its tile's, with the ink that
 * goes on it. It is made for the foot of a message of the Chat; a page can
 * have one too, from catalogue 10 on.
 */
import { Band, Button, Column, defineApp, Page, Row, Text } from '@iii-dev/native-ui'

const Root = () => (
  <Page title="Reports">
    <Column gap={16} padding={16}>
      <Band padding={16} gap={12}>
        <Text role="title">May is ready</Text>
        <Text>42 pages, made this morning</Text>
        <Row gap={8}>
          <Button kind="primary">Open</Button>
          <Button>Copy link</Button>
        </Row>
      </Band>
      <Text tone="secondary">April and March are in the archive.</Text>
    </Column>
  </Page>
)

defineApp({ catalog: 10, pages: { root: Root } })
