/** Declares catalogue 11, never asks what the app draws, and uses what catalogue 13 added. */
import {
  Avatar,
  Badge,
  Card,
  Chip,
  Column,
  defineApp,
  ListRow,
  Markdown,
  MessageField,
  Page,
  Text,
} from '../../src/index'

defineApp({
  catalog: 11,
  pages: {
    root: () => (
      <Page title="One" onPress={() => {}}>
        <Column>
          <Card kind="raised">
            <MessageField value="hello" />
          </Card>
          <Text fontWeight="semibold">Two</Text>
          <Badge solid hue="teal">
            3
          </Badge>
          <Avatar name="Bia" solid />
          <Chip count="2">Three</Chip>
          <Markdown text="Four" size={15} names="person:" />
          <ListRow title="Five" compact titleWeight="semibold" />
        </Column>
      </Page>
    ),
  },
})
