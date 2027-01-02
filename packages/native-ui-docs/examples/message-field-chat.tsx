/**
 * What catalogue 13 gave the older pieces, together in a conversation: compact rows with a full count, faces in a whole
 * hue, words of 15 with the names in them, a quote in a quiet card, reactions with their number, a title to press.
 */
import {
  Avatar,
  Badge,
  Card,
  Chip,
  Column,
  createSignal,
  defineApp,
  For,
  type Hue,
  iii,
  ListDetail,
  ListRow,
  Markdown,
  MessageField,
  type MessageText,
  Page,
  Row,
  Scroll,
  Text,
} from '@iii-dev/native-ui'

interface Message {
  who: string
  hue: Hue
  at: string
  text: string
  quote?: { who: string; text: string }
}

const ROOMS = [
  { name: 'launch', unread: 2 },
  { name: 'design', unread: 0 },
  { name: 'general', unread: 0 },
]
const FIRST: Message[] = [
  { who: 'Bia Ramos', hue: 'amber', at: '9:41', text: 'The launch page is up for review.' },
  {
    who: 'Dani Rocha',
    hue: 'rose',
    at: '10:05',
    quote: { who: 'Caio Lima', text: 'We keep the current price until March.' },
    text: 'This answers the price question.',
  },
  { who: 'Caio Lima', hue: 'purple', at: '14:11', text: '[@Ana](person:ana) **0.9.3**, the one from this morning.' },
]

function Conversation() {
  const [sent, setSent] = createSignal(FIRST)
  const [text, setText] = createSignal<string | MessageText>('')
  const [liked, setLiked] = createSignal(false)
  const send = (words: string) => {
    if (!words.trim()) return
    setSent((all) => [...all, { who: 'Ana Souza', hue: 'blue', at: 'now', text: words }])
    setText({ text: '', caret: [0, 0] })
  }
  return (
    <Page title="# launch" subtitle="Everything for the launch" onPress={() => iii.ui.toast('The conversation')}>
      <Scroll weight={1}>
        <Column gap={18} padding={16}>
          <For each={sent()}>
            {(m) => (
              <Row gap={12} align="start">
                <Avatar name={m.who} hue={m.hue} solid size={36} />
                <Column weight={1} gap={4}>
                  <Row gap={8} align="center">
                    <Text role="strong" fontWeight="semibold" text={m.who} />
                    <Text role="idSmall" tone="faint" text={m.at} />
                  </Row>
                  {m.quote ? (
                    <Card kind="quiet">
                      <Text role="small" fontWeight="semibold" text={m.quote.who} />
                      <Text role="small" tone="muted" text={m.quote.text} />
                    </Card>
                  ) : null}
                  <Markdown text={m.text} size={15} names="person:" onLink={(to) => iii.ui.toast(to)} />
                </Column>
              </Row>
            )}
          </For>
          <Row gap={6} padding={[0, 0, 0, 48]}>
            <Chip hue="teal" selected={liked()} count={liked() ? '3' : '2'} onPress={() => setLiked((on) => !on)}>
              👍
            </Chip>
            <Chip count="1">🚀</Chip>
          </Row>
        </Column>
      </Scroll>
      <Column padding={[0, 12, 12, 12]}>
        <Card kind="raised">
          <MessageField
            placeholder="Message # launch"
            padding={[14, 18, 14, 18]}
            value={text()}
            onChange={setText}
            onSubmit={send}
          />
        </Card>
      </Column>
    </Page>
  )
}

function Root() {
  const [open, setOpen] = createSignal(true)
  return (
    <ListDetail
      showDetail={open()}
      listWidth={240}
      onDismiss={() => setOpen(false)}
      list={
        <Page title="Team chat">
          <Column padding={[8, 0]}>
            <For each={ROOMS}>
              {(room, i) => (
                <ListRow
                  compact
                  icon="hash"
                  title={room.name}
                  titleWeight={room.unread || i() === 0 ? 'semibold' : 'medium'}
                  tone={room.unread || i() === 0 ? 'default' : 'muted'}
                  selected={i() === 0}
                  onPress={() => setOpen(true)}
                  trailing={
                    room.unread ? (
                      <Badge hue="teal" solid>
                        {String(room.unread)}
                      </Badge>
                    ) : undefined
                  }
                />
              )}
            </For>
          </Column>
        </Page>
      }
      detail={<Conversation />}
    />
  )
}

defineApp({ catalog: 13, pages: { root: Root } })
