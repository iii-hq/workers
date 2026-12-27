/** An agent looking into a problem (N14): for how long, what it has, what it noted, and what still comes. */

import {
  type Accessor,
  Button,
  Card,
  Chart,
  Column,
  createEffect,
  createMemo,
  createSignal,
  For,
  Row,
  Show,
  type StepItem,
  Steps,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { openChat } from '../actions'
import { type Hours, type Look as LookOf, readBundle, readNotes } from '../model/api'
import { paceText, spread } from '../model/hours'
import { asksYou, type Card as ProblemCard } from '../model/problems'
import { clockTime, count, HOUR, MINUTE } from '../model/time'
import { sinceText, tookLine } from '../model/words'
import { clock, FN, here, looks, now, useOf } from '../store'
import { digits, Gap, Section } from '../ui'
import type { Subject } from './problem'
import { barsOf } from './today'

/** `git:7f3c2e1…` as `7f3c2e1`. */
const commitOf = (checkout: string | null) => checkout?.replace(/^git:/, '').slice(0, 7) ?? null

export function Look(props: { subject: Subject }) {
  const c = () => props.subject.card() as ProblemCard
  const look = () => c().look ?? props.subject.details()?.look ?? null
  const id = props.subject.id
  const kept = useOf(
    id,
    FN.evidence,
    () => (look()?.errorId ? { occurrence_id: look()?.errorId ?? '' } : null),
    readBundle,
  )
  const notes = useOf(id, FN.look, () => (look() ? { investigation_id: look()?.id ?? '' } : null), readNotes)
  const took = () => tookLine(looks())
  const steps = createMemo((): StepItem[] => {
    const l = look()
    const bundle = kept.value()
    const commit = commitOf(l?.checkout ?? null)
    const worker = c().problem.worker
    const error = props.subject.errors()?.find((e) => e.id === l?.errorId)
    return [
      {
        title: `Kept all about ${l?.errorId === props.subject.errors()?.[0]?.id ? 'the last' : 'the'} error`,
        detail: bundle
          ? `${count(bundle.spans.length, 'span')} and ${count(bundle.logs.length, 'log line')} of that call`
          : 'What it said, and the call it was in',
        end: error && sinceText(clock(), error.at, now()),
        state: 'done',
      },
      l?.repository && l.readsCode
        ? {
            title: 'Found the code',
            detail: `${worker}, in ${l.repository}`,
            end: commit ?? undefined,
            state: 'done',
          }
        : {
            title: 'No code to read',
            detail: l?.repository
              ? 'The harness here is too old to keep an agent in one folder. Update it, and look again.'
              : `No repository is set for ${worker}`,
            state: 'skipped',
          },
      asksYou(c())
        ? {
            title: 'The agent waits for your answer',
            detail: 'It asked to use something. It goes on once you answer in the conversation.',
            state: 'active',
          }
        : {
            title: l?.readsCode ? 'An agent is reading both' : 'An agent is reading it',
            detail: l?.readsCode
              ? 'It reads your code and searches GitHub, and changes neither.'
              : 'It searches GitHub too, and changes nothing.',
            state: 'active',
          },
      {
        title: 'The cause, with its evidence',
        detail: 'It shows here, and you can send the fix',
        state: 'pending',
      },
    ]
  })
  return (
    <Column gap={20} testTag="looking">
      <Column gap={2} padding={[0, 16]}>
        <Row gap={12}>
          <Text role="micro" tone="muted" weight={1}>
            LOOKING INTO IT
          </Text>
          <Text role="codeSmall" tone="muted">
            {look() ? `since ${sinceText(clock(), (look() as LookOf).startedAt, now())}` : ''}
          </Text>
        </Row>
        <Timestamp testTag="look-clock" at={here(look()?.startedAt)} style="elapsed" role="display" size={digits()} />
        <Text tone="secondary">{[took(), 'You can leave this page.'].filter(Boolean).join(' ')}</Text>
        <Text tone="secondary" visible={!!c().problem.brief}>
          What it knew before stays here until it is done.
        </Text>
      </Column>
      <Steps testTag="steps" items={steps()} padding={[0, 16]} />
      <Show when={notes.value()?.length}>
        <Section testTag="notes" title="ON THE WAY" aside="in the agent’s words">
          <Card gap={8}>
            <For each={[...(notes.value() ?? [])].reverse()}>
              {(note) => (
                <Row gap={10} align="start">
                  <Timestamp at={note.at} style="time" role="codeSmall" tone="muted" />
                  <Text weight={1}>{note.text}</Text>
                </Row>
              )}
            </For>
          </Card>
        </Section>
      </Show>
      <Show when={look()?.sessionId}>
        {(session: Accessor<string>) => (
          <Row padding={[0, 16]}>
            <Button
              testTag="conversation"
              kind={asksYou(c()) ? 'primary' : 'outline'}
              small
              icon="message-circle"
              onPress={() => {
                props.subject.hold()
                void openChat(session())
              }}
            >
              Open the conversation
            </Button>
          </Row>
        )}
      </Show>
    </Column>
  )
}

// ── Meanwhile ───────────────────────────────────────────────────────────────

/** The bars since it began: as fine as shows all of it. */
const STEPS = [5 * MINUTE, 10 * MINUTE, 30 * MINUTE, HOUR]
const BARS = 18

/** The bars since the last errors began to come, the last one holding `now`. `known`: from when on none means none. */
export function sinceBars(
  c: ProblemCard,
  h: Hours,
  now: number,
  known: number,
  many = BARS,
): { from: number; to: number; n: number; known: boolean }[] {
  const { since } = c.stretch
  const step = STEPS.find((x) => now - since < (many - 1) * x) ?? HOUR
  const top = (Math.floor(now / step) + 1) * step
  const start = top - many * step
  return spread(h, start, step, many).map((n, i) => {
    const from = start + i * step
    return { from, to: from + step, n, known: from >= known }
  })
}

export function SinceItBegan(props: { subject: Subject }) {
  const c = () => props.subject.card() as ProblemCard
  const [picked, setPicked] = createSignal<number | null>(null)
  createEffect(() => {
    props.subject.id()
    setPicked(null)
  })
  const bars = createMemo(() => sinceBars(c(), props.subject.hours(), now(), props.subject.known()))
  const selected = () => {
    const at = picked()
    if (at !== null) return at
    let last = BARS - 1
    bars().forEach((b, i) => {
      if (b.n) last = i
    })
    return last
  }
  const it = () => bars()[selected()]
  /** The last error of the bar picked. */
  const error = () => (props.subject.errors() ?? []).find((e) => it() && e.at >= it().from && e.at < it().to)
  const ends = [0, 6, 12]
  const hm = (at: number) => clockTime(clock(), at).slice(0, 5)
  return (
    <Show when={bars().some((b) => b.n)}>
      <Section testTag="since" title="SINCE IT BEGAN" aside={paceText(c().stretch)}>
        <Column gap={6}>
          <Chart
            testTag="since-bars"
            kind="bar"
            height={56}
            min={0}
            zeros
            series={barsOf(bars())}
            tones={bars().map((b) => (b.n ? (c().going ? 'danger' : 'warning') : 'faint'))}
            labels={bars().map((b) => hm(b.from))}
            selected={selected()}
            onSelect={(i: number) => setPicked(i)}
          />
          <Row justify="spaceBetween">
            <For each={ends}>
              {(i) => (
                <Text role="codeSmall" tone="muted">
                  {hm(bars()[i].from)}
                </Text>
              )}
            </For>
            <Text role="codeSmall" tone="muted">
              now
            </Text>
          </Row>
        </Column>
        <Gap from={bars()[0].from} worker={c().problem.worker} />
        <Card testTag="since-card" gap={4}>
          <Row gap={12}>
            <Text role="code" weight={1}>
              {error() ? hm(error()?.at ?? 0) : `${hm(it().from)} to ${hm(it().to)}`}
            </Text>
            <Text>{it().n ? count(it().n, 'error') : it().known ? 'No error' : 'None known'}</Text>
          </Row>
          <Text role="small" tone="secondary" maxLines={6}>
            {error()?.message ??
              (it().n ? 'What it said is on its own page.' : it().known ? 'Quiet.' : 'Nothing is known of it.')}
          </Text>
        </Card>
      </Section>
    </Show>
  )
}
