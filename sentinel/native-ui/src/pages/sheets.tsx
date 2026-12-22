/** What a problem's buttons ask before they act: when it is solved, what to send to an agent, where to look from. */

import {
  type Accessor,
  Button,
  Column,
  createEffect,
  createSignal,
  iii,
  ListRow,
  Row,
  Sheet,
  Show,
  Switch,
  Text,
  TextField,
  untrack,
} from '@iii-dev/native-ui'
import { close, copy, findOut, fixMessage } from '../actions'
import type { Cause, Look, Occurrence, Problem } from '../model/api'
import { clockTime } from '../model/time'
import { dayName, upper, why } from '../model/words'
import { clock, markSent, now, toast } from '../store'

/** One of a few answers, picked with a tap. */
export function Choice(props: { testTag: string; on: boolean; label: string; say: string; onPress: () => void }) {
  return (
    <ListRow
      testTag={props.testTag}
      icon={props.on ? 'circle-dot' : 'circle'}
      title={props.label}
      subtitle={props.say}
      selected={props.on}
      onPress={props.onPress}
    />
  )
}

/** Cancel, and what the sheet is for. A sheet brings its own margins, here and below. */
function Buttons(props: { testTag: string; act: string; busy: boolean; onCancel: () => void; onAct: () => void }) {
  return (
    <Row gap={8} padding={[12, 0, 16, 0]}>
      <Button testTag={`${props.testTag}-cancel`} kind="outline" weight={1} onPress={props.onCancel}>
        Cancel
      </Button>
      <Button
        testTag={`${props.testTag}-act`}
        kind="primary"
        weight={1}
        loading={props.busy}
        enabled={iii.env.online}
        onPress={props.onAct}
      >
        {props.act}
      </Button>
    </Row>
  )
}

/** `When is it solved?`, for it and for the ones with the same cause. */
export function SolvedSheet(props: {
  open: boolean
  problem: Problem
  others: readonly Problem[]
  /** A fix is on its way: it is solved when a new version brings it. */
  coming?: boolean
  onClose: () => void
}) {
  const [later, setLater] = createSignal(false)
  const [all, setAll] = createSignal(true)
  const [busy, setBusy] = createSignal(false)
  createEffect(() => {
    if (props.open) setLater(untrack(() => !!props.problem.version && (props.coming ?? false)))
  })
  const act = async () => {
    if (busy()) return
    setBusy(true)
    try {
      if (await close(props.problem, later(), all() ? props.others : [])) props.onClose()
    } finally {
      setBusy(false)
    }
  }
  const n = () => props.others.length
  return (
    <Sheet testTag="solved-sheet" open={props.open} title="When is it solved?" onDismiss={props.onClose}>
      <Column>
        <Choice
          testTag="solved-now"
          on={!later()}
          label="It is solved now"
          say="The next error opens it again."
          onPress={() => setLater(false)}
        />
        <Show when={props.problem.version}>
          {(version: Accessor<string>) => (
            <Choice
              testTag="solved-later"
              on={later()}
              label={`When the next version of ${props.problem.worker} runs`}
              say={`What ${version()} still does stays quiet. An error on another one opens it.`}
              onPress={() => setLater(true)}
            />
          )}
        </Show>
        <Show when={n()}>
          <Row gap={12} padding={[12, 0]} align="center">
            <Text weight={1}>
              {n() === 1 ? 'Close the one with the same cause too' : `Close the ${n()} with the same cause too`}
            </Text>
            <Switch testTag="solved-all" checked={all()} onChange={setAll} />
          </Row>
        </Show>
        <Buttons testTag="solved" act="Close it" busy={busy()} onCancel={props.onClose} onAct={() => void act()} />
      </Column>
    </Sheet>
  )
}

/** The message that goes to an agent, for the person to change before it does. */
export function FixSheet(props: {
  open: boolean
  problem: Problem
  cause: Cause | null
  repository: string | null
  onClose: () => void
}) {
  const [text, setText] = createSignal('')
  const [busy, setBusy] = createSignal(false)
  createEffect(() => {
    const cause = props.cause
    if (props.open && cause) setText(untrack(() => fixMessage(props.problem, cause)))
  })
  const send = async () => {
    const said = text().trim()
    if (busy() || !said) return
    setBusy(true)
    try {
      if (!(await iii.chat.start(said.slice(0, 32_000)))) {
        toast('The Chat did not open. Copy the message instead.', 'error')
        return
      }
      markSent(props.problem.id, props.cause?.investigationId ?? '')
      props.onClose()
    } catch (e) {
      toast(`Couldn’t open the Chat: ${why(e)}`, 'error')
    } finally {
      setBusy(false)
    }
  }
  return (
    <Sheet testTag="fix-sheet" open={props.open} title="Ask an agent to fix it" onDismiss={props.onClose}>
      <Column gap={12} padding={[0, 0, 16, 0]}>
        <Text role="small" tone="muted">
          {`This goes to a new chat${props.repository ? `: choose ${props.repository} there` : ''}. Change what you like.`}
        </Text>
        <TextField testTag="fix-text" lines={9} value={text()} onChange={setText} label="The message" />
        <Row gap={8}>
          <Button testTag="fix-copy" kind="outline" onPress={() => void copy(text())}>
            Copy
          </Button>
          <Button
            testTag="fix-send"
            kind="primary"
            weight={1}
            loading={busy()}
            enabled={!!text().trim()}
            onPress={() => void send()}
          >
            Send to a new chat
          </Button>
        </Row>
      </Column>
    </Sheet>
  )
}

/** The hint's room: the worker takes 2000 bytes, and a letter can be 4. */
const HINT = 500

/** Which error an agent begins at, and what the person already knows. */
export function LookAgainSheet(props: {
  open: boolean
  problem: Problem
  last: Occurrence | null
  first: Occurrence | null
  look: Look | undefined
  onClose: () => void
}) {
  const [from, setFrom] = createSignal<'last' | 'first'>('last')
  const [hint, setHint] = createSignal('')
  const [busy, setBusy] = createSignal(false)
  createEffect(() => {
    if (!props.open) return
    setFrom('last')
    setHint('')
  })
  const moment = (o: Occurrence) => {
    const day = dayName(clock(), o.at, now())
    return `${upper(day)} at ${clockTime(clock(), o.at).slice(0, 5)}`
  }
  const on = (o: Occurrence) => (o.version ? `, on ${o.version}` : '')
  const other = () => (props.first && props.first.id !== props.last?.id && props.first.whole ? props.first : null)
  const act = async () => {
    if (busy()) return
    setBusy(true)
    try {
      const error = from() === 'first' ? other() : props.last
      if (await findOut(props.problem, { errorId: error?.id, hint: hint().slice(0, HINT) })) props.onClose()
    } finally {
      setBusy(false)
    }
  }
  return (
    <Sheet testTag="again-sheet" open={props.open} title="Start from which error?" onDismiss={props.onClose}>
      <Column>
        <Show when={props.last}>
          {(o: Accessor<Occurrence>) => (
            <Choice
              testTag="again-last"
              on={from() === 'last' || !other()}
              label={moment(o())}
              say={`The last one${on(o())}`}
              onPress={() => setFrom('last')}
            />
          )}
        </Show>
        <Show when={other()}>
          {(o: Accessor<Occurrence>) => (
            <Choice
              testTag="again-first"
              on={from() === 'first'}
              label={moment(o())}
              say={`The first one ever${on(o())}`}
              onPress={() => setFrom('first')}
            />
          )}
        </Show>
        <TextField
          testTag="again-hint"
          padding={[12, 0, 0, 0]}
          value={hint()}
          onChange={setHint}
          placeholder="Something you know about it"
          error={hint().length > HINT ? `At most ${HINT} letters go to the agent` : null}
        />
        <Buttons testTag="again" act="Look again" busy={busy()} onCancel={props.onClose} onAct={() => void act()} />
      </Column>
    </Sheet>
  )
}
