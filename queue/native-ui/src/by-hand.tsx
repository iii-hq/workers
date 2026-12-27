/** One message sent to a topic by hand, like the last one seen there: what goes and where is on the screen before it does. */

import {
  Button,
  Column,
  createEffect,
  createMemo,
  createSignal,
  iii,
  type JsonValue,
  Segmented,
  Show,
  type StepItem,
  Steps,
  Text,
  TextField,
  untrack,
  ValueView,
  withValueAt,
} from '@iii-dev/native-ui'
import { publish } from './actions'
import { unsendable } from './letter'
import { arranged, firstOf, hintsFor, titleText, tooLong } from './model/letters'
import { clockTime, grouped, SECOND } from './model/time'
import { useExample } from './parts'
import { clock, clockNow, load, now, queueOf, readingOf } from './store'
import { Section } from './ui'

interface Sent {
  at: number
  name: string
  /** The totals when it went. */
  delivered: number | null
  failed: number | null
}

export function SendByHand(props: { topic: string }) {
  const queue = () => queueOf(props.topic)
  const [data, setData] = createSignal<JsonValue | null>(null)
  const [json, setJson] = createSignal<string | null>(null)
  const [busy, setBusy] = createSignal(false)
  const [sent, setSent] = createSignal<Sent | null>(null)
  /** The last message seen here: one that gave up, or one that waits. */
  const example = useExample(queue, () => data() === null && json() === null)
  // The first one found stays: what the person types must not be swept away by the next reading.
  createEffect(() => {
    const like = example()
    // The start of a long one is not what to send.
    if (like && !like.cut.length && untrack(data) === null && untrack(json) === null)
      setData(() =>
        arranged(
          like.data,
          untrack(() => firstOf(readingOf(props.topic))),
        ),
      )
  })
  const text = () => json() ?? (data() === null ? '' : JSON.stringify(data(), null, 2))
  const parsed = createMemo((): { value: JsonValue } | { error: string } | null => {
    if (json() === null) return data() === null ? null : { value: data() as JsonValue }
    if (!text().trim()) return null
    try {
      return { value: JSON.parse(text()) as JsonValue }
    } catch {
      return { error: 'This is not JSON yet' }
    }
  })
  /** The fields with a number that would not go as it is written. */
  const long = () => {
    const p = parsed()
    return p && 'value' in p ? tooLong(p.value) : []
  }
  const fields = () => {
    const d = data()
    return d !== null && typeof d === 'object'
  }
  const pick = (i: number) => {
    const p = parsed()
    if (i === 1) return setJson(text())
    if (p && 'error' in p) return
    if (p) setData(() => p.value)
    setJson(null)
  }
  const send = async () => {
    const p = parsed()
    if (!p || 'error' in p || long().length || busy()) return
    setBusy(true)
    // The totals from before it goes: what was done until now is not this one.
    await load()
    const q = queue()
    const before = { delivered: q?.delivered ?? null, failed: q?.failed ?? null }
    const letter = { id: 'it', data: p.value } as Parameters<typeof titleText>[0]
    if (await publish(props.topic, p.value)) {
      setSent({ at: clockNow(), name: titleText(letter, readingOf(props.topic)), ...before })
    }
    setBusy(false)
  }
  const steps = (): StepItem[] => {
    const s = sent()
    const q = queue()
    if (!s) return []
    const first: StepItem = {
      title: s.name === 'it' ? 'Sent' : `Sent ${s.name}`,
      detail: 'To everyone who listens.',
      end: clockTime(clock(), s.at, true),
      state: 'done',
    }
    // Without totals nothing here can tell what became of it.
    if (s.delivered === null || q?.delivered == null) return [first]
    const [done, failed] = [q.delivered - s.delivered, (q.failed ?? 0) - (s.failed ?? 0)]
    // The totals are the topic's: they don't say which message it was.
    if (failed > 0) {
      return [
        first,
        {
          title: failed === 1 ? 'One gave up since' : `${grouped(failed)} gave up since`,
          detail: 'It may be this one.',
          state: 'failed',
        },
      ]
    }
    if (done > 0) {
      return [
        first,
        {
          title: `${grouped(done)} more done since you sent it`,
          detail: `None gave up. The queue counts them all together: it doesn’t say which ${done === 1 ? 'one' : 'ones'}.`,
          state: 'done',
        },
      ]
    }
    const quiet = now() - s.at > 30 * SECOND
    return [
      first,
      {
        title: 'Waiting for it',
        detail: quiet
          ? 'It is still in line, being handled, or waiting for its next try.'
          : 'This takes a second or two.',
        state: 'active',
      },
    ]
  }
  return (
    <Section
      title="SEND ONE BY HAND"
      aside={data() !== null && json() === null ? 'like the last one' : null}
      testTag="by-hand"
    >
      <Show
        when={!sent()}
        fallback={
          <Column gap={12}>
            <Steps testTag="sent-steps" items={steps()} />
            <Button testTag="send-another" kind="outline" onPress={() => setSent(null)}>
              Send another
            </Button>
          </Column>
        }
      >
        <Column gap={12}>
          <Segmented
            testTag="send-as"
            compact
            visible={fields()}
            options={['Fields', 'JSON']}
            selected={json() === null ? 0 : 1}
            onSelect={pick}
          />
          <Show
            when={fields() && json() === null}
            fallback={
              <TextField
                testTag="send-json"
                mono
                lines={6}
                autocorrect={false}
                placeholder={'{ "to": "…" }'}
                label="What is inside, as JSON"
                error={(() => {
                  const p = parsed()
                  return p && 'error' in p ? p.error : undefined
                })()}
                value={text()}
                onChange={setJson}
              />
            }
          >
            <ValueView
              testTag="send-fields"
              value={data() ?? {}}
              editable
              hints={hintsFor(data() ?? {}, readingOf(props.topic))}
              onEdit={(path, value) => setData((d) => withValueAt(d ?? {}, path, value))}
            />
          </Show>
          <Text role="small" tone="muted" visible={long().length > 0} testTag="digits">
            {long().length ? unsendable(long()) : ''}
          </Text>
          <Text role="small" tone="muted">
            {`Everyone who listens to ${props.topic} gets it, as a real message.`}
          </Text>
          <Button
            testTag="send-go"
            kind="outline"
            icon="send"
            loading={busy()}
            enabled={iii.env.online && !!parsed() && !('error' in (parsed() ?? {})) && !long().length}
            onPress={() => void send()}
          >
            {`Send to ${props.topic}`}
          </Button>
        </Column>
      </Show>
    </Section>
  )
}
