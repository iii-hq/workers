/**
 * A chat: a List anchored at the bottom that loads older messages on
 * `onStartReached`, Avatars, Timestamps and Markdown, a composer, and a delete you can undo.
 */
import {
  Avatar,
  Card,
  Column,
  createList,
  createSignal,
  defineApp,
  IconButton,
  iii,
  List,
  Markdown,
  onMount,
  Page,
  Row,
  Text,
  TextField,
  Timestamp,
} from '@iii-dev/native-ui'

interface Message {
  id: number
  /** 0: someone else's (the first template), 1: mine (the second). */
  kind: 0 | 1
  who: string
  text: string
  at: number
}

interface Older {
  messages: Omit<Message, 'kind'>[]
  more: boolean
}

const ME = 'You'

function Root() {
  const log = createList<Message>({ key: 'id', kind: 'kind' })
  const [draft, setDraft] = createSignal('')
  const [more, setMore] = createSignal(true)
  const [loading, setLoading] = createSignal(false)
  let next = 10_000

  const older = async () => {
    if (loading() || !more()) return
    setLoading(true)
    const before = log.items()[0]?.id ?? 200
    const page = await iii.call<Older>('docs::messages::older', { before })
    log.splice(0, 0, ...page.messages.map((m) => ({ ...m, kind: 0 as const })))
    setMore(page.more)
    setLoading(false)
  }
  onMount(() => void older())

  const send = async () => {
    const text = draft().trim()
    if (!text) return
    setDraft('')
    log.splice(log.items().length, 0, { id: next++, kind: 1, who: ME, text, at: Date.now() })
    const reply = await iii.call<Omit<Message, 'id' | 'kind'>>('docs::chat::reply', { text })
    log.splice(log.items().length, 0, { ...reply, id: next++, kind: 0 })
  }

  const remove = async (message: Message) => {
    const index = log.items().findIndex((m) => m.id === message.id)
    log.remove(message.id)
    const undo = await iii.ui.toast('Message deleted', { action: 'Undo' })
    if (undo) log.splice(Math.min(index, log.items().length), 0, message)
  }

  return (
    <Page
      title="Chat"
      subtitle={loading() ? 'Loading older messages…' : more() ? 'Scroll up for older messages' : 'The whole history'}
      bottom={
        <Row padding={[8, 12]} gap={8} align="center">
          <TextField
            weight={1}
            placeholder="Message"
            imeAction="send"
            value={draft()}
            onChange={setDraft}
            onSubmit={() => void send()}
          />
          <IconButton icon="send" label="Send" enabled={draft().trim().length > 0} onPress={() => void send()} />
        </Row>
      }
    >
      <List
        weight={1}
        source={log}
        anchor="bottom"
        gap={10}
        contentPadding={[12, 16]}
        onStartReached={() => void older()}
        templates={[
          (row) => (
            <Row gap={10}>
              <Avatar name={row.who} size={28} />
              <Column weight={1} gap={2}>
                <Row gap={6} align="center">
                  <Text role="smallStrong">{row.who}</Text>
                  <Timestamp at={row.at} style="short" role="small" tone="muted" />
                </Row>
                <Markdown dense>{row.text}</Markdown>
              </Column>
            </Row>
          ),
          (row) => (
            <Row justify="end">
              <Card tone="accent" gap={2} onLongPress={(message: Message) => void remove(message)}>
                <Markdown dense>{row.text}</Markdown>
                <Timestamp at={row.at} style="time" role="small" tone="muted" />
              </Card>
            </Row>
          ),
        ]}
      />
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root } })
