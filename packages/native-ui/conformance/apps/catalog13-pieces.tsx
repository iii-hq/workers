/**
 * Catalogue 13, what it gave the older pieces, in the rows of a List and bound to their items, as a conversation has
 * them: a message is held for its menu, whose groups have a line between them.
 */
import {
  Avatar,
  Badge,
  Band,
  Box,
  Button,
  Card,
  Chip,
  Column,
  createList,
  createSignal,
  defineApp,
  type Hue,
  IconButton,
  Image,
  iii,
  List,
  ListDetail,
  ListRow,
  Markdown,
  Page,
  Row,
  Text,
} from '@iii-dev/native-ui'

interface Room {
  id: string
  name: string
  open: boolean
  weight: 'medium' | 'semibold'
  many: string
}

interface Message {
  id: number
  who: string
  hue: Hue
  fill: string
  whole: boolean
  text: string
  names: string
  size: number
  kind: 'plain' | 'quiet'
  likes: string
  mine: boolean
}

function Root() {
  const rooms = createList<Room>({ key: 'id' })
  rooms.set([
    { id: 'launch', name: 'launch', open: true, weight: 'semibold', many: '2' },
    { id: 'design', name: 'design', open: false, weight: 'medium', many: '' },
  ])
  const messages = createList<Message>({ key: 'id' })
  messages.set([
    {
      id: 1,
      who: 'Bia',
      hue: 'amber',
      fill: '#F68D1F',
      whole: true,
      text: '[@Ana](person:ana) it is up',
      names: 'person:',
      size: 15,
      kind: 'plain',
      likes: '2',
      mine: false,
    },
  ])
  const [width, setWidth] = createSignal<number | null>(288)
  const [panel, setPanel] = createSignal(false)
  const menu = async (m: Message) => {
    const taken = await iii.ui.actionMenu(null, {
      title: m.who,
      actions: [
        { label: 'Reply', icon: 'reply' },
        { label: 'Quote', icon: 'message-square-quote' },
        { label: 'Delete', icon: 'trash-2', destructive: true, divider: true },
      ],
    })
    if (taken === 1) messages.update(m.id, { kind: 'quiet', likes: '3', mine: true, size: 16, fill: '#1D3A8A' })
  }
  return (
    <ListDetail
      showDetail
      listWidth={width()}
      list={
        <List
          testTag="rooms"
          source={rooms}
          templates={[
            (r) => (
              <ListRow
                compact
                title={r.name}
                selected={r.open}
                titleWeight={r.weight}
                trailing={
                  <Badge hue="teal" solid visible={r.open}>
                    {r.many}
                  </Badge>
                }
              />
            ),
          ]}
        />
      }
      detail={
        <Page
          testTag="page"
          title="# launch"
          onPress={() => setWidth(null)}
          bottom={
            <Box
              testTag="foot"
              above={
                <Card kind="raised" width={392} visible={panel()}>
                  <Text>Files from this computer</Text>
                </Card>
              }
              onDismiss={() => setPanel(false)}
            >
              <Button testTag="plus" icon="plus" onPress={() => setPanel(true)} />
            </Box>
          }
        >
          <List
            testTag="log"
            weight={1}
            anchor="bottom"
            source={messages}
            templates={[
              (m) => (
                <Card kind={m.kind} onLongPress={(one: Message) => void menu(one)}>
                  <Box hover={<IconButton icon="reply" label="Reply" onPress={(one: Message) => void menu(one)} />}>
                    <Row gap={12}>
                      <Avatar name={m.who} hue={m.hue} solid={m.whole} />
                      <Column weight={1}>
                        <Text fontWeight="semibold">{m.who}</Text>
                        <Markdown size={m.size} names={m.names}>
                          {m.text}
                        </Markdown>
                        <Card flush>
                          <Image
                            height={92}
                            a11yLabel="The launch page"
                            src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGMQ2bEMAAJWAXPXWu2CAAAAAElFTkSuQmCC"
                          />
                        </Card>
                        <Card flush>
                          <Band fill={m.fill} padding={[8, 12]}>
                            <Text>Thu 15:00</Text>
                          </Band>
                        </Card>
                        <Chip hue="teal" selected={m.mine} count={m.likes}>
                          👍
                        </Chip>
                      </Column>
                    </Row>
                  </Box>
                </Card>
              ),
            ]}
          />
        </Page>
      }
    />
  )
}

defineApp({ catalog: 13, pages: { root: Root } })
