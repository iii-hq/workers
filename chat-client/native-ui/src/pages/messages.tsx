/** The messages of a conversation or a thread, what can be done with one, and the field to write in. */
import {
  Avatar,
  Badge,
  type Bound,
  Button,
  Card,
  Chip,
  Column,
  createEffect,
  createList,
  createSignal,
  Divider,
  EmptyState,
  For,
  Icon,
  IconButton,
  Image,
  iii,
  itemHandler,
  List,
  Markdown,
  Row,
  Sheet,
  Show,
  Spinner,
  Text,
  TextField,
  Timestamp,
} from '@iii-dev/native-ui'
import type { Conversation, Message } from '../api'
import { act, call, say } from '../api'
import { LEAD } from '../parts'
import { type Attached, isPicture, type Row as MessageRow, type Reaction, rows } from '../rows'
import type { Talk } from '../talk'
import { openFile, pickFile } from './files'

const EMOJI = ['👍', '❤️', '😂', '🎉', '👀', '✅', '🙏', '🔥', '💯', '😮', '😢', '👎']
/** Where the words of a message begin: under the name, beside the picture of who wrote it. */
const GAP = 10
const INDENT = LEAD + GAP

/** What was written and not sent, while the app runs. It is not kept on the device: it may be private. */
const drafts = new Map<string, string>()

const link = (href: string) => {
  // The host takes no other scheme and asks before it opens one.
  if (/^(https?|mailto):/i.test(href)) void iii.openUrl(href)
}

export function Messages(props: { talk: Talk; thread: boolean; writable: boolean; onEdit: (m: Message) => void }) {
  const list = createList<MessageRow>({ key: 'key', kind: 'kind' })
  createEffect(() => list.set(rows(props.talk.messages(), props.talk.newAfter(), props.thread)))
  const find = (row: MessageRow) => props.talk.messages().find((m) => m.id === row.key)

  /** The files beside the picture that is drawn, in the places of the row. */
  const attached = (row: MessageRow, at: number) => {
    const m = find(row)
    const rest = m?.files.filter((f) => f !== m.files.find(isPicture))
    if (m && rest?.[at]) void openFile(m, rest[at])
  }
  const picture = (row: MessageRow) => {
    const m = find(row)
    const f = m?.files.find(isPicture)
    if (m && f) void openFile(m, f)
  }
  const files = (row: MessageRow) => {
    const m = find(row)
    if (m) void pickFile(m)
  }
  /** The message the person is choosing a reaction for. */
  const [reacting, setReacting] = createSignal<Message | null>(null)
  const mine = (m: Message | null, emoji: string) => !!m?.reactions.some((r) => r.emoji === emoji && r.mine)
  const react = (m: Message | null | undefined, emoji: string | undefined) => {
    setReacting(null)
    if (m && emoji && props.writable)
      void act(() => call('message::react', { message: m.id, emoji, on: !mine(m, emoji) }))
  }
  const thread = (row: MessageRow) => {
    const m = find(row)
    if (m && !props.thread) void iii.nav.push('thread', { conversation: m.conversation, message: m.id })
  }
  const retry = (row: MessageRow) => {
    const m = find(row)
    if (m?.error) void act(() => call('message::retry', { id: m.outbox_id }))
  }
  const menu = async (row: MessageRow) => {
    const m = find(row)
    if (!m || m.happened || m.deleted) return
    const actions: { label: string; icon: string; destructive?: boolean; run: () => unknown }[] = []
    if (m.sending || m.error) {
      if (m.error) {
        actions.push({
          label: 'Send again',
          icon: 'send',
          run: () => act(() => call('message::retry', { id: m.outbox_id })),
        })
      }
      actions.push({
        label: m.error ? 'Discard' : "Don't send",
        icon: 'trash-2',
        destructive: true,
        run: () => act(() => call('message::discard', { id: m.outbox_id })),
      })
    } else {
      if (props.writable) actions.push({ label: 'React', icon: 'heart', run: () => setReacting(m) })
      if (!props.thread) actions.push({ label: 'Reply in a thread', icon: 'message-square', run: () => thread(row) })
    }
    if (m.text)
      actions.push({ label: 'Copy text', icon: 'copy', run: () => act(() => iii.clipboard.writeText(m.text)) })
    if (m.files.length > 0)
      actions.push({
        label: m.files.length === 1 ? 'Open file' : 'Open files',
        icon: 'paperclip',
        run: () => pickFile(m),
      })
    if (!m.sending && !m.error && !m.mine)
      actions.push({
        label: 'Mark unread from here',
        icon: 'eye-off',
        run: () => act(() => call('conversation::read', { conversation: m.conversation, seq: Math.max(0, m.seq - 1) })),
      })
    if (!m.sending && !m.error && m.mine && props.writable) {
      if (m.text) actions.push({ label: 'Edit', icon: 'pencil', run: () => props.onEdit(m) })
      actions.push({
        label: 'Delete',
        icon: 'trash-2',
        destructive: true,
        run: async () => {
          const yes = await iii.ui.confirm({
            title: 'Delete this message?',
            message: 'It is deleted for everyone, with its files. This cannot be undone.',
            confirm: 'Delete',
            destructive: true,
          })
          if (yes) await act(() => call('message::delete', { message: m.id }))
        },
      })
    }
    const which = await iii.ui.actionMenu(null, { actions: actions.map(({ run: _, ...a }) => a) })
    await actions[which]?.run()
  }

  const File = (p: { of: Bound<Attached>; at: number }) => (
    <Card visible={p.of.on} padding={[8, 12]} onPress={(row: MessageRow) => attached(row, p.at)}>
      <Row gap={10} align="center">
        <Icon name={p.of.icon} size={18} tone="muted" />
        <Column gap={0} weight={1}>
          <Text role="smallStrong" maxLines={1} overflow="middle" text={p.of.name} />
          <Text role="small" tone="faint" text={p.of.size} />
        </Column>
      </Row>
    </Card>
  )
  const Said = (p: { of: Bound<Reaction>; at: number }) => (
    <Chip
      testTag={`reaction-${p.at}`}
      visible={p.of.on}
      selected={p.of.mine}
      text={p.of.text}
      onPress={(row: MessageRow) => {
        const m = find(row)
        react(m, m?.reactions[p.at]?.emoji)
      }}
    />
  )
  const Body = (p: { row: Bound<MessageRow> }) => (
    <Column gap={6}>
      <Markdown
        visible={p.row.hasText}
        selectable
        text={p.row.text}
        onLink={itemHandler((_: MessageRow, href: string) => link(href))}
      />
      <Image
        visible={p.row.hasPicture}
        file={p.row.picture}
        aspect={p.row.aspect}
        width={p.row.width}
        radius={8}
        a11yLabel="Picture"
        onPress={itemHandler((row: MessageRow) => picture(row))}
      />
      <File of={p.row.file0} at={0} />
      <File of={p.row.file1} at={1} />
      <File of={p.row.file2} at={2} />
      <Button visible={p.row.hasMoreFiles} small kind="ghost" icon="paperclip" text={p.row.moreFiles} onPress={files} />
      <Row visible={p.row.hasReactions} wrap gap={6}>
        <Said of={p.row.reaction0} at={0} />
        <Said of={p.row.reaction1} at={1} />
        <Said of={p.row.reaction2} at={2} />
        <Said of={p.row.reaction3} at={3} />
        <Said of={p.row.reaction4} at={4} />
        <Said of={p.row.reaction5} at={5} />
      </Row>
      <Row visible={p.row.hasReplies} gap={4} align="center">
        <Avatar name={p.row.replier0} size={20} />
        <Avatar visible={p.row.hasReplier1} name={p.row.replier1} size={20} />
        <Button small kind="ghost" text={p.row.replies} onPress={thread} />
        <Badge visible={p.row.hasFresh} variant="accent" text={p.row.fresh} />
      </Row>
      <Row visible={p.row.hasNote} gap={6} align="center">
        <Icon name={p.row.noteIcon} size={12} tone={p.row.noteTone} />
        <Text role="small" tone={p.row.noteTone} weight={1} text={p.row.note} />
        <Button visible={p.row.failed} small text="Send again" onPress={retry} />
      </Row>
    </Column>
  )
  const More = () => (
    <IconButton icon="ellipsis" label="More about this message" size={28} tone="faint" onPress={menu} />
  )

  return (
    <Show
      when={!props.talk.error()}
      fallback={
        <EmptyState
          icon="circle-alert"
          title="These messages could not be read"
          description={props.talk.error() ?? ''}
          actions={<Button onPress={() => void props.talk.load()}>Try again</Button>}
        />
      }
    >
      <List
        testTag={props.thread ? 'replies' : 'messages'}
        weight={1}
        anchor="bottom"
        contentPadding={[8, 12]}
        source={list}
        onStartReached={() => void props.talk.older()}
        templates={[
          (row) => (
            <Row gap={GAP} padding={[12, 0, 2, 0]} align="start">
              <Avatar name={row.name} size={LEAD} />
              <Column gap={2} weight={1}>
                <Row gap={8} align="center">
                  <Text role="strong" text={row.name} maxLines={1} />
                  <Badge visible={row.agent} icon="bot" text="agent" />
                  <Timestamp at={row.at} style="dateTime" role="small" tone="faint" weight={1} />
                  <More />
                </Row>
                <Body row={row} />
              </Column>
            </Row>
          ),
          (row) => (
            <Row gap={GAP} padding={[4, 0, 2, INDENT]} align="start">
              <Column weight={1}>
                <Body row={row} />
              </Column>
              <More />
            </Row>
          ),
          (row) => (
            <Column gap={4} padding={[10, 0, 4, INDENT]}>
              <Row gap={8} align="center">
                <Text role="small" tone="muted" text={row.name} />
                <Timestamp at={row.at} style="dateTime" role="small" tone="faint" />
              </Row>
              <Row visible={row.hasNote} gap={6} align="center">
                <Icon name={row.noteIcon} size={12} tone={row.noteTone} />
                <Text role="small" tone={row.noteTone} weight={1} text={row.note} />
              </Row>
            </Column>
          ),
          () => (
            <Row gap={10} padding={[14, 0, 2, 0]} align="center">
              <Divider weight={1} alignSelf="center" />
              <Text role="smallStrong" tone="accent">
                New messages
              </Text>
              <Divider weight={1} alignSelf="center" />
            </Row>
          ),
        ]}
        empty={
          <Show when={!props.talk.loading()} fallback={<Spinner padding={32} />}>
            <EmptyState
              icon="message-circle"
              title="Nothing here yet"
              description={props.writable ? 'Write the first message below.' : null}
            />
          </Show>
        }
      />
      <Sheet testTag="reactions" open={reacting() !== null} title="React" onDismiss={() => setReacting(null)}>
        <Row wrap gap={8} padding={[4, 0, 16, 0]}>
          <For each={EMOJI}>
            {(emoji) => (
              <Button
                testTag={`react-${emoji}`}
                kind={mine(reacting(), emoji) ? 'primary' : 'secondary'}
                onPress={() => react(reacting(), emoji)}
              >
                {emoji}
              </Button>
            )}
          </For>
        </Row>
      </Sheet>
    </Show>
  )
}

export function Composer(props: {
  conversation: Conversation
  thread: string | null
  editing: Message | null
  onEdited: () => void
}) {
  const key = props.thread ?? props.conversation.id
  const [text, setText] = createSignal(drafts.get(key) ?? '')
  const [busy, setBusy] = createSignal(false)
  let told = 0
  createEffect((was: Message | null) => {
    const now = props.editing
    if (now && now !== was) setText(now.text)
    if (!now && was) setText(drafts.get(key) ?? '')
    return now
  }, null)

  const change = (value: string) => {
    setText(value)
    if (props.editing) return
    drafts.set(key, value)
    if (value.trim() && Date.now() - told > 4000) {
      told = Date.now()
      void call('typing', { conversation: props.conversation.id, thread: props.thread }).catch(() => {})
    }
  }
  const send = async () => {
    const words = text().trim()
    if (!words || busy()) return
    const editing = props.editing
    setBusy(true)
    if (!editing) {
      drafts.delete(key)
      setText('')
    }
    try {
      if (editing) {
        await call('message::edit', { message: editing.id, text: words })
        props.onEdited()
      } else await call('message::send', { conversation: props.conversation.id, thread: props.thread, text: words })
    } catch (error) {
      iii.ui.toast(say(error), 'error')
      // What the person wrote is not lost, and does not run over what they wrote since.
      if (!editing) change(text() ? `${words}\n${text()}` : words)
    } finally {
      setBusy(false)
      // The others take a sign that comes right after the message for one about it: the next one goes in 2 s.
      told = Date.now() - 2000
    }
  }

  const ready = () => !busy() && text().trim() !== ''
  return (
    <Column gap={6} padding={[8, 12]}>
      <Show when={props.editing}>
        <Row gap={8} align="center">
          <Icon name="pencil" size={14} tone="muted" />
          <Text role="small" tone="secondary" weight={1}>
            Editing your message
          </Text>
          <Button testTag="cancel-edit" small kind="ghost" onPress={props.onEdited}>
            Cancel
          </Button>
        </Row>
      </Show>
      <Row gap={8} align="end">
        <TextField
          testTag={props.thread ? 'reply' : 'message'}
          weight={1}
          lines={2}
          placeholder={
            props.thread
              ? 'Reply…'
              : `Message ${props.conversation.kind === 'direct' ? '' : '#'}${props.conversation.title}`
          }
          value={text()}
          onChange={change}
        />
        <Button
          testTag={props.thread ? 'send-reply' : 'send'}
          a11yLabel={props.editing ? 'Save' : 'Send'}
          icon={props.editing ? 'check' : 'arrow-up'}
          kind={ready() ? 'primary' : 'outline'}
          enabled={ready()}
          onPress={() => void send()}
        />
      </Row>
    </Column>
  )
}
