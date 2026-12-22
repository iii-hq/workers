/** Something small, read and answered without leaving the list (G11 A). */

import {
  type Accessor,
  Button,
  Column,
  createSignal,
  Divider,
  Row,
  Sheet,
  Show,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { answer, approve, open } from '../actions'
import { Body } from '../body'
import type { Card, Person } from '../model/api'
import { nameOf, sayCard } from '../model/say'
import { Who } from '../ui'
import { Hunk } from './shared'

/** Whether a few words or a yes are what it waits for. */
export const quick = (c: Card): boolean => c.waits?.reason === 'reply' || c.waits?.reason === 'review'

export function Peek(props: { card: Card | null; me: Person | null; onClose: () => void }) {
  return (
    <Sheet
      testTag="peek"
      open={!!props.card}
      title={props.card ? `${props.card.repo} #${props.card.number}` : undefined}
      onDismiss={props.onClose}
    >
      <Show when={props.card}>
        {(c: Accessor<Card>) => <Inside card={c()} me={props.me as Person} onClose={props.onClose} />}
      </Show>
    </Sheet>
  )
}

function Inside(props: { card: Card; me: Person; onClose: () => void }) {
  const [typed, setTyped] = createSignal('')
  const [busy, setBusy] = createSignal(false)
  const waits = () => props.card.waits
  const replies = () => waits()?.reason === 'reply'
  const go = async () => {
    if (busy()) return
    setBusy(true)
    const ok = replies() ? await answer(props.card, typed()) : await approve(props.card, props.card.pr?.head ?? '')
    setBusy(false)
    if (ok) props.onClose()
  }
  const whole = () => {
    props.onClose()
    open(props.card)
  }
  return (
    <Column gap={14} padding={[0, 0, 16, 0]}>
      <Text role="title" onPress={whole} testTag="peek-title">
        {props.card.title}
      </Text>
      <Row gap={10} align="center">
        <Who who={props.card.author} />
        <Text weight={1}>{sayCard(props.card, props.me)}</Text>
      </Row>
      <Divider />
      <Body text={props.card.excerpt} at={props.card} dense />
      <Show when={replies() && waits()?.hunk}>
        <Hunk hunk={waits()?.hunk ?? ''} path={waits()?.path ?? ''} line={waits()?.line ?? null} side={waits()?.side} />
      </Show>
      <Show when={replies() && waits()?.text}>
        <Row gap={10}>
          <Show when={waits()?.who}>{(who: Accessor<Person>) => <Who who={who()} />}</Show>
          <Column weight={1}>
            <Body text={waits()?.text ?? ''} at={props.card} dense />
          </Column>
        </Row>
      </Show>
      <Show when={replies()}>
        <TextField
          testTag="peek-answer"
          placeholder={waits()?.who ? `Answer ${nameOf(waits()?.who as Person)}` : 'Your answer'}
          lines={2}
          value={typed()}
          onChange={setTyped}
        />
      </Show>
      <Row gap={10}>
        <Button testTag="peek-open" weight={1} kind="outline" onPress={whole}>
          Open
        </Button>
        <Button
          testTag="peek-do"
          weight={1}
          kind="primary"
          loading={busy()}
          enabled={!replies() || !!typed().trim()}
          onPress={() => void go()}
        >
          {replies() ? 'Send' : 'Approve'}
        </Button>
      </Row>
    </Column>
  )
}
