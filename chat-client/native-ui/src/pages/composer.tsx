/** The field to write in, of a conversation and of a thread. */
import { Button, Column, createEffect, createSignal, Icon, iii, Row, Show, Text, TextField } from '@iii-dev/native-ui'
import type { Conversation, Message } from '../api'
import { call, say } from '../api'
import { used } from '../own'
import { Paused } from '../paused'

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
  let told = 0
  createEffect((was: Message | null) => {
    const now = props.editing
    if (now && now !== was) setText(now.text)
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
    </Column>
  )
}
