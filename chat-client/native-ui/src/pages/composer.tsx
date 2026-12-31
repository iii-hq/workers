/** The field to write in, of a conversation and of a thread. */
import {
  Button,
  Checkbox,
  Column,
  createEffect,
  createSignal,
  Icon,
  iii,
  Row,
  Show,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import type { Conversation, Message } from '../api'
import { call, say } from '../api'
import { used } from '../own'
import { Paused } from '../paused'
import { quoted, setQuoted } from '../quote'

/** What was written and not sent, while the app runs. It is not kept on the device: it may be private. */
const drafts = new Map<string, string>()

export function Composer(props: {
  conversation: Conversation
  thread: string | null
  editing: Message | null
  onEdited: () => void
}) {
  const key = props.thread ?? props.conversation.id
  const [text, setText] = createSignal(drafts.get(key) ?? '')
  const [busy, setBusy] = createSignal(false)
  /** In a thread: the answer goes to the conversation, too. Off again after each. */
  const [also, setAlso] = createSignal(false)
  let told = 0
  createEffect((was: Message | null) => {
    const now = props.editing
    // Of what was passed on only the note is one's own.
    if (now && now !== was) setText(now.forward ? now.forward.note : now.text)
    if (!now && was) setText(drafts.get(key) ?? '')
    return now
  }, null)

  const change = (value: string) => {
    setText(value)
    used()
    if (props.editing) return
    drafts.set(key, value)
    if (value.trim() && Date.now() - told > 4000) {
      told = Date.now()
      void call('typing', { conversation: props.conversation.id, thread: props.thread }).catch(() => {})
    }
  }
  createEffect(() => {
    const quote = quoted()
    if (quote?.key !== key) return
    setQuoted(null)
    const begun = text().trimEnd()
    change(begun ? `${begun}\n\n${quote.text}` : quote.text)
  })
  const send = async () => {
    const words = text().trim()
    if (!ready()) return
    const editing = props.editing
    const both = !!props.thread && also()
    setBusy(true)
    if (!editing) {
      drafts.delete(key)
      setText('')
      setAlso(false)
    }
    try {
      if (editing) {
        await call('message::edit', { message: editing.id, text: words })
        props.onEdited()
      } else
        await call('message::send', {
          conversation: props.conversation.id,
          thread: props.thread,
          text: words,
          ...(both ? { also: true } : {}),
        })
    } catch (error) {
      iii.ui.toast(say(error), 'error')
      // What the person wrote is not lost, and does not run over what they wrote since.
      if (!editing) {
        change(text() ? `${words}\n${text()}` : words)
        setAlso(both)
      }
    } finally {
      setBusy(false)
      // The others take a sign that comes right after the message for one about it: the next one goes in 2 s.
      told = Date.now() - 2000
    }
  }

  const ready = () => !busy() && (text().trim() !== '' || !!props.editing?.forward)
  return (
    <Column gap={6} padding={[8, 12]}>
      <Paused conversation={props.conversation} />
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
      <Show when={props.thread && !props.editing}>
        <Checkbox
          testTag="also"
          text={
            props.conversation.kind === 'direct'
              ? 'Also send to the conversation'
              : `Also send to #${props.conversation.title}`
          }
          checked={also()}
          onChange={setAlso}
        />
      </Show>
    </Column>
  )
}
