/** The messages of a conversation or a thread, what can be done with one, and the field to write in. */
import {
  Avatar,
  type Bound,
  Button,
  Column,
  createEffect,
  createList,
  createSignal,
  EmptyState,
  Icon,
  IconButton,
  Image,
  iii,
  itemHandler,
  List,
  Markdown,
  Row,
  Show,
  Spinner,
  Text,
  TextField,
  Timestamp,
} from '@iii-dev/native-ui'
import type { Conversation, Message } from '../api'
import { act, call, say } from '../api'
import { hostFile, type Row as MessageRow, rows, size } from '../rows'
import type { Talk } from '../talk'

const EMOJI = ['👍', '❤️', '😂', '🎉', '👀', '✅', '🙏', '👎']

/** What was written and not sent, while the app runs. It is not kept on the device: it may be private. */
const drafts = new Map<string, string>()

const link = (href: string) => {
  // The host takes no other scheme and asks before it opens one.
  if (/^(https?|mailto):/i.test(href)) void iii.openUrl(href)
}

export function Messages(props: { talk: Talk; thread: boolean; onEdit: (m: Message) => void }) {
  const list = createList<MessageRow>({ key: 'key', kind: 'kind' })
  createEffect(() => list.set(rows(props.talk.messages(), props.talk.newAfter())))
  const find = (row: MessageRow) => props.talk.messages().find((m) => m.id === row.key)

  const file = async (m: Message, f: Message['files'][number]) => {
    const where = await iii.ui.actionMenu(null, {
      title: f.name,
      subtitle: size(f.size),
      actions: [
        { label: 'Share…', icon: 'share' },
        { label: 'Save', icon: 'download' },
      ],
    })
    const sent = { file: hostFile(m.id, f.id), mime: f.mime, filename: f.name }
    if (where === 0) await act(() => iii.share(sent))
    if (where === 1) await act(async () => iii.ui.toast(`Saved: ${(await iii.saveFile(sent)).path}`, 'success'))
  }
  const files = async (row: MessageRow) => {
    const m = find(row)
    if (!m || m.files.length === 0) return
    if (m.files.length === 1) return file(m, m.files[0])
    const which = await iii.ui.actionMenu(null, {
      title: 'Files',
      actions: m.files.map((f) => ({ label: f.name, icon: 'file' })),
    })
    if (which >= 0) await file(m, m.files[which])
  }
  const react = async (m: Message) => {
    const mine = (emoji: string) => m.reactions.some((r) => r.emoji === emoji && r.mine)
    const which = await iii.ui.actionMenu(null, {
      title: 'React',
      actions: EMOJI.map((e) => ({ label: e, checked: mine(e) })),
    })
    if (which >= 0)
      await act(() => call('message::react', { message: m.id, emoji: EMOJI[which], on: !mine(EMOJI[which]) }))
  }
  const thread = (row: MessageRow) => {
    const m = find(row)
    if (m && !props.thread) void iii.nav.push('thread', { conversation: m.conversation, message: m.id })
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
      actions.push({ label: 'React', icon: 'heart', run: () => react(m) })
      if (!props.thread) actions.push({ label: 'Reply in a thread', icon: 'message-square', run: () => thread(row) })
    }
    if (m.text)
      actions.push({ label: 'Copy text', icon: 'copy', run: () => act(() => iii.clipboard.writeText(m.text)) })
    if (m.files.length > 0)
      actions.push({
        label: m.files.length === 1 ? 'Open file' : 'Open files',
        icon: 'paperclip',
        run: () => files(row),
      })
    if (!m.sending && !m.error && !m.mine)
      actions.push({
        label: 'Mark unread from here',
        icon: 'eye-off',
        run: () => act(() => call('conversation::read', { conversation: m.conversation, seq: Math.max(0, m.seq - 1) })),
      })
    if (!m.sending && !m.error && m.mine) {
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

  const Body = (p: { row: Bound<MessageRow> }) => (
    <Column gap={6} weight={1}>
      <Markdown
        visible={p.row.hasText}
        dense
        selectable
        text={p.row.text}
        onLink={itemHandler((_: MessageRow, href: string) => link(href))}
      />
      <Image
        visible={p.row.hasPicture}
        file={p.row.picture}
        aspect={p.row.aspect}
        radius={8}
        a11yLabel="Picture"
        onPress={itemHandler((row: MessageRow) => void files(row))}
      />
      <Button visible={p.row.hasFiles} small kind="outline" icon="paperclip" text={p.row.files} onPress={files} />
      <Text visible={p.row.hasReactions} role="small" text={p.row.reactions} />
      <Button
        visible={p.row.hasReplies}
        small
        kind="ghost"
        icon="message-square"
        text={p.row.replies}
        onPress={thread}
      />
      <Text visible={p.row.hasNote} role="micro" tone={p.row.noteTone} text={p.row.note} />
    </Column>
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
            <Row gap={10} padding={[8, 0, 2, 0]} align="start">
              <Avatar name={row.name} size={32} />
              <Column gap={2} weight={1}>
                <Row gap={8} align="center">
                  <Text role="strong" text={row.name} maxLines={1} />
                  <Timestamp at={row.at} style="dateTime" role="micro" tone="muted" weight={1} />
                  <IconButton icon="ellipsis" label="More about this message" size={28} onPress={menu} />
                </Row>
                <Body row={row} />
              </Column>
            </Row>
          ),
          (row) => (
            <Row gap={10} padding={[2, 0, 2, 42]} align="start">
              <Body row={row} />
              <IconButton icon="ellipsis" label="More about this message" size={28} onPress={menu} />
            </Row>
          ),
          (row) => (
            <Column gap={2} padding={[4, 0, 4, 42]}>
              <Row gap={8} align="center">
                <Text role="micro" tone="muted" text={row.name} />
                <Timestamp at={row.at} style="dateTime" role="micro" tone="faint" />
              </Row>
              <Text visible={row.hasNote} role="micro" tone={row.noteTone} text={row.note} />
            </Column>
          ),
          () => (
            <Row gap={8} padding={[6, 0]} align="center">
              <Icon name="arrow-down" size={14} tone="accent" />
              <Text role="smallStrong" tone="accent">
                New messages
              </Text>
            </Row>
          ),
        ]}
        empty={
          <Show when={!props.talk.loading()} fallback={<Spinner padding={32} />}>
            <EmptyState icon="message-circle" title="Nothing here yet" description="Write the first message below." />
          </Show>
        }
      />
    </Show>
  )
}

export function Composer(props: {
  conversation: Conversation
  thread: string | null
  editing: Message | null
  onEdited: () => void
  typing: string | null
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

  return (
    <Column gap={4} padding={[8, 12]}>
      <Show when={props.editing}>
        <Row gap={8} align="center">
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
        <IconButton
          testTag={props.thread ? 'send-reply' : 'send'}
          icon={props.editing ? 'check' : 'send'}
          label={props.editing ? 'Save' : 'Send'}
          tone="accent"
          enabled={!busy() && text().trim() !== ''}
          onPress={() => void send()}
        />
      </Row>
      <Show when={props.typing}>
        <Text role="micro" tone="muted">
          {props.typing} is writing…
        </Text>
      </Show>
      <Show when={props.conversation.kind !== 'open' && !props.typing}>
        <Row gap={4} align="center">
          <Icon name="lock" size={12} tone="muted" />
          <Text role="micro" tone="muted">
            Encrypted: the server cannot read it
          </Text>
        </Row>
      </Show>
    </Column>
  )
}
