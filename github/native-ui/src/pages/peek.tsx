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
import type { Card, Person, Told } from '../model/api'
import { nameOf, sayCard } from '../model/say'
import { Gone, Moved, useFront } from '../seen'
import { type Reading, useWords } from '../store'
import { Act, useHere, Who } from '../ui'
import { Hunk, questionOf } from './shared'

/** Whether a few words or a yes are what it waits for. */
export const quick = (c: Card): boolean => c.waits?.reason === 'reply' || c.waits?.reason === 'review'

interface Peeked {
  me: Person | null
  list: Reading<Told>
  /** The card as the list has it now, nothing once it left. */
  now: (c: Card) => Card | undefined
  onClose: () => void
}
/** `card`: as it was when it was touched. */
export function Peek(props: Peeked & { card: Card | null }) {
  return (
    <Sheet
      testTag="peek"
      open={!!props.card}
      title={props.card ? `${props.card.repo} #${props.card.number}` : undefined}
      onDismiss={props.onClose}
    >
      <Show when={props.card} keyed>
        {(c: Card) => <Inside card={c} me={props.me} list={props.list} now={props.now} onClose={props.onClose} />}
      </Show>
    </Sheet>
  )
}

function Inside(props: Peeked & { card: Card }) {
  const { card, seen, item, gone } = useFront(
    props,
    () => props.now(props.card),
    props.list,
    undefined,
    () => busy(),
  )
  const [typed, setTyped, send, going] = useWords(props.card.repo, questionOf(props.card))
  const here = useHere()
  const [busy, setBusy] = createSignal(false)
  const me = () => props.me as Person
  const waits = () => props.card.waits
  const replies = () => waits()?.reason === 'reply'
  const go = async () => {
    if (busy()) return
    setBusy(true)
    const ok = replies() ? await send((text) => answer(props.card, text)) : await approve(props.card, seen.sha())
    setBusy(false)
    if (ok && here()) props.onClose()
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
        <Text weight={1}>{sayCard(card(), me())}</Text>
      </Row>
      <Divider />
      <Body text={card().excerpt} at={props.card} on={props.card.url} dense />
      <Show when={replies() && waits()?.hunk}>
        <Hunk hunk={waits()?.hunk ?? ''} path={waits()?.path ?? ''} line={waits()?.line ?? null} side={waits()?.side} />
      </Show>
      <Show when={replies() && waits()?.text}>
        <Row gap={10}>
          <Show when={waits()?.who}>{(who: Accessor<Person>) => <Who who={who()} />}</Show>
          <Column weight={1}>
            <Body text={waits()?.text ?? ''} at={props.card} on={props.card.url} dense />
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
      <Show
        when={gone()}
        fallback={
          <Show when={!replies()}>
            <Moved seen={seen} />
          </Show>
        }
      >
        <Gone item={item.value()} me={me()} />
      </Show>
      <Row gap={10}>
        <Button testTag="peek-open" weight={1} kind="outline" onPress={whole}>
          Open
        </Button>
        <Act
          testTag="peek-do"
          about={seen.about()}
          weight={1}
          kind="primary"
          loading={busy() || going()}
          visible={replies() || !gone()}
          enabled={replies() ? !!typed().trim() : seen.ready()}
          onPress={() => void go()}
        >
          {replies() ? 'Send' : 'Approve'}
        </Act>
      </Row>
    </Column>
  )
}
