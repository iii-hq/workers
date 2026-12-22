/** The rules of a named queue as a sentence: tap a word to change it, and see what it comes to before saving. */

import {
  Button,
  Card,
  Chip,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Diff,
  Divider,
  Icon,
  iii,
  type JsonObject,
  Page,
  Row,
  Scroll,
  Sentence,
  Show,
  Slider,
  Text,
  Timeline,
  untrack,
} from '@iii-dev/native-ui'
import { saveRules } from '../actions'
import type { Queue, Rules } from '../model/api'
import { fieldsOf } from '../model/letters'
import { clearAt, paceOf } from '../model/pace'
import {
  AT_A_TIME,
  changesOf,
  configOf,
  type Form,
  formOf,
  lastsFor,
  MAX_AT_A_TIME,
  MAX_TRIES,
  OUTLAST,
  orderText,
  type Slot,
  sentenceOf,
  TIMEOUTS,
  triesAt,
  triesToOutlast,
  WAITS,
} from '../model/rules'
import { count, grouped, MINUTE, plural, spanText, whenText } from '../model/time'
import { useExample } from '../parts'
import { clock, now, overview, queueOf, readingOf } from '../store'
import { Inset, NoQueue, Section, SIDE, Stale, Waiting, whole } from '../ui'
import { callsOf } from './queue'

export function RulesPage(props: { params: JsonObject }) {
  const name = String(props.params.queue ?? '')
  const queue = () => queueOf(name)
  return (
    <Show
      when={queue()?.rules}
      fallback={
        <Page title="Rules" subtitle={name}>
          <Show when={queue()} fallback={overview() ? <NoQueue name={name} /> : <Waiting />}>
            <Text padding={16} tone="muted" testTag="no-rules">
              {`${name} is a topic: its rules are in the code of whoever listens to it.`}
            </Text>
          </Show>
        </Page>
      }
    >
      {(rules) => <Editor queue={queue() as Queue} rules={rules()} />}
    </Show>
  )
}

function Editor(props: { queue: Queue; rules: Rules }) {
  const name = () => props.queue.name
  const [form, setForm] = createSignal<Form>(formOf(props.rules))
  const [slot, setSlot] = createSignal<Slot | null>('tries')
  const [diff, setDiff] = createSignal(false)
  const [busy, setBusy] = createSignal(false)
  /** The rules the form began from: someone else may change them meanwhile. */
  const [from, setFrom] = createSignal(props.rules)
  createEffect(() => {
    const rules = props.rules
    if (changesOf(rules, untrack(from)) === 0) return
    // Untouched, the form follows what is saved; touched, the person's words stay and the diff is against the new.
    if (changesOf(untrack(from), untrack(form)) === 0) setForm(formOf(rules))
    setFrom(rules)
  })
  const changes = () => changesOf(props.rules, form())
  const set = (part: Partial<Form>) => setForm({ ...form(), ...part })
  const waiting = () => props.queue.waiting ?? 0
  const save = async () => {
    if (busy()) return
    setBusy(true)
    const rules = props.rules
    const next = form()
    const said =
      next.waitMs !== rules.waitMs && waiting() > 0 && !next.inOrderBy
        ? `Saved. The ${grouped(waiting())} that ${plural(waiting(), 'waits keeps its', 'wait keep their')} old wait`
        : 'Saved, and in use now'
    if (await saveRules(name(), rules, next, said)) setDiff(false)
    setBusy(false)
  }
  const discard = () => {
    setForm(formOf(props.rules))
    setDiff(false)
  }
  return (
    <Page
      title="Rules"
      subtitle={name()}
      bottom={
        <Row gap={8} padding={[8, 16]} align="center">
          <Column weight={1}>
            <Text role="strong" testTag="changes-count">
              {changes() ? count(changes(), 'change') : 'No change yet'}
            </Text>
            <Text
              role="small"
              tone="muted"
              testTag="diff-toggle"
              onPress={changes() ? () => setDiff(!diff()) : undefined}
            >
              {!changes() ? 'Tap a word to change it' : diff() ? 'Hide the diff' : 'See the diff'}
            </Text>
          </Column>
          <Button testTag="discard" kind="ghost" visible={changes() > 0} enabled={!busy()} onPress={discard}>
            Discard
          </Button>
          <Button
            testTag="save"
            kind="primary"
            loading={busy()}
            enabled={changes() > 0 && iii.env.online}
            onPress={() => void save()}
          >
            Save
          </Button>
        </Row>
      }
    >
      <Scroll testTag="rules" gap={20} padding={[16, 0, 32, 0]}>
        <Inset gap={20}>
          <Stale />
          <Sentence
            testTag="sentence"
            role="display"
            parts={sentenceOf(form()).map((p) => (typeof p === 'string' ? p : { ...p, text: whole(p.text) }))}
            active={slot() ?? undefined}
            onSelect={(id) => setSlot(slot() === id ? null : (id as Slot))}
          />
          <Show when={slot()}>{(s) => <Change queue={name()} slot={s()} form={form()} set={set} />}</Show>
        </Inset>
        <Show when={diff() && changes() > 0}>
          <Section title="WHAT CHANGES" testTag="changes">
            <Diff testTag="diff" kind="block" before={props.rules.all} after={configOf(props.rules, form())} />
          </Section>
        </Show>
        <Failing queue={name()} form={form()} />
        <Divider inset={SIDE} />
        <AtThisPace queue={props.queue} changed={form().atATime !== props.rules.atATime} atATime={form().atATime} />
      </Scroll>
    </Page>
  )
}

/** The editor of one word. */
function Change(props: { queue: string; slot: Slot; form: Form; set: (part: Partial<Form>) => void }) {
  const f = () => props.form
  /** Steps through a list of values that are not evenly apart. */
  const nearest = (all: readonly number[], value: number) =>
    all.reduce((best, v, i) => (Math.abs(v - value) < Math.abs(all[best] - value) ? i : best), 0)
  return (
    <Card gap={12} testTag={`change-${props.slot}`}>
      <Show when={props.slot === 'tries'}>
        <Heading title="How many tries" value={String(f().tries)} />
        <Slider
          testTag="tries"
          a11yLabel="How many tries"
          min={1}
          max={MAX_TRIES}
          step={1}
          value={Math.min(f().tries, MAX_TRIES)}
          onChange={(tries) => props.set({ tries })}
        />
        <Row gap={8} wrap>
          {OUTLAST.map(([label, span]) => (
            <Chip
              testTag={`outlast-${label}`}
              selected={f().tries === triesToOutlast(span, f().waitMs)}
              onPress={() => props.set({ tries: triesToOutlast(span, f().waitMs) })}
            >
              {`Outlast ${label}`}
            </Chip>
          ))}
        </Row>
      </Show>
      <Show when={props.slot === 'wait'}>
        <Heading title="The first wait" value={spanText(f().waitMs)} />
        <Slider
          testTag="wait"
          a11yLabel="The first wait"
          min={0}
          max={WAITS.length - 1}
          step={1}
          value={nearest(WAITS, f().waitMs)}
          onChange={(i) => props.set({ waitMs: WAITS[Math.round(i)] })}
        />
        <Row gap={8} wrap>
          {[1000, 10_000, MINUTE, 5 * MINUTE].map((ms) => (
            <Chip testTag={`wait-${ms}`} selected={f().waitMs === ms} onPress={() => props.set({ waitMs: ms })}>
              {spanText(ms)}
            </Chip>
          ))}
        </Row>
      </Show>
      <Show when={props.slot === 'atATime'}>
        <Heading title="How many at a time" value={String(f().atATime)} />
        <Slider
          testTag="at-a-time"
          a11yLabel="How many at a time"
          min={1}
          max={MAX_AT_A_TIME}
          step={1}
          value={Math.min(f().atATime, MAX_AT_A_TIME)}
          onChange={(atATime) => props.set({ atATime })}
        />
        <Row gap={8} wrap>
          {AT_A_TIME.map((n) => (
            <Chip testTag={`at-a-time-${n}`} selected={f().atATime === n} onPress={() => props.set({ atATime: n })}>
              {String(n)}
            </Chip>
          ))}
        </Row>
      </Show>
      <Show when={props.slot === 'order'}>
        <OrderChoice queue={props.queue} form={f()} set={props.set} />
      </Show>
      <Show when={props.slot === 'timeout'}>
        <Heading title="How long a try may take" value={spanText(f().timeoutMs)} />
        <Row gap={8} wrap>
          {TIMEOUTS.map((ms) => (
            <Chip
              testTag={`timeout-${ms}`}
              selected={f().timeoutMs === ms}
              onPress={() => props.set({ timeoutMs: ms })}
            >
              {spanText(ms)}
            </Chip>
          ))}
        </Row>
        <Text role="small" tone="muted">
          A try that takes longer counts as failed.
        </Text>
      </Show>
    </Card>
  )
}

const Heading = (props: { title: string; value: string }) => (
  <Row gap={12}>
    <Text weight={1}>{props.title}</Text>
    <Text testTag="value">{props.value}</Text>
  </Row>
)

/** Any order, or in order for each value of a field: the fields are the ones seen in its messages. */
function OrderChoice(props: { queue: string; form: Form; set: (part: Partial<Form>) => void }) {
  // One of its messages is enough to know their fields.
  const like = useExample(
    () => queueOf(props.queue),
    () => true,
  )
  const fields = createMemo(() => {
    const seen = new Set<string>()
    if (props.form.inOrderBy) seen.add(props.form.inOrderBy)
    for (const [name, field] of readingOf(props.queue).fields) {
      if (field.types.has('string') || field.types.has('number')) seen.add(name)
    }
    for (const [name, v] of Object.entries(fieldsOf(like()?.data) ?? {})) {
      if (typeof v === 'string' || typeof v === 'number') seen.add(name)
    }
    return [...seen].slice(0, 12)
  })
  return (
    <>
      <Heading title="Which one goes next" value={orderText(props.form)} />
      <Row gap={8} wrap>
        <Chip testTag="order-any" selected={!props.form.inOrderBy} onPress={() => props.set({ inOrderBy: null })}>
          in any order
        </Chip>
        {fields().map((field) => (
          <Chip
            testTag={`order-${field}`}
            selected={props.form.inOrderBy === field}
            onPress={() => props.set({ inOrderBy: field })}
          >
            {`in order for each ${field}`}
          </Chip>
        ))}
      </Row>
      <Text role="small" tone="muted">
        {props.form.inOrderBy
          ? `One at a time for each ${props.form.inOrderBy}: one that fails holds the ones after it. One without ${props.form.inOrderBy} is never called: it gives up when its tries run out.`
          : fields().length
            ? 'One that fails lets the others pass.'
            : 'The fields to keep an order by show here once a message was seen.'}
      </Text>
    </>
  )
}

/** The tries of a message that keeps failing, on a line of time. */
function Failing(props: { queue: string; form: Form }) {
  const lasts = () => lastsFor(props.form)
  /** The longest trouble named above that these rules outlast. */
  const outlasts = () => [...OUTLAST].reverse().find(([, span]) => span <= lasts())
  const start = createMemo(() => {
    lasts()
    return untrack(now) - lasts() - MINUTE
  })
  const calls = () => callsOf(props.queue) ?? 'the function'
  const words = () => {
    if (props.form.tries === 1) return 'One that fails is not tried again: it waits for you.'
    const best = outlasts()
    return best
      ? `Whatever is down for ${best[0] === 'a day' ? 'a day' : best[0]} is back before the last try. A try can only come later, when others wait in front.`
      : `If ${calls()} is down for longer than ${spanText(lasts())}, messages give up.`
  }
  return (
    <Section
      title="IF IT KEEPS FAILING"
      aside={`${count(props.form.tries, 'try', 'tries')}, then it waits for you`}
      testTag="failing"
    >
      <Show when={props.form.tries > 1}>
        <Timeline
          testTag="failing-line"
          dense
          labelWidth={0}
          height={48}
          from={start()}
          to={start() + lasts() * 1.01}
          tracks={[
            {
              id: 'tries',
              label: 'Tries',
              hue: 'blue',
              marks: triesAt(props.form).map((at, i, all) => ({
                at: start() + at,
                state: i === all.length - 1 ? ('failed' as const) : ('ok' as const),
              })),
            },
          ]}
          highlights={
            outlasts() ? [{ at: start(), for: (outlasts() as readonly [string, number])[1], tone: 'warning' }] : []
          }
        />
        <Row gap={12}>
          <Text role="codeSmall" tone="muted" weight={1}>
            first try
          </Text>
          <Text role="codeSmall" tone="danger" testTag="gives-up-at">
            {`gives up at ${spanText(lasts())}`}
          </Text>
        </Row>
      </Show>
      <Text tone="secondary" testTag="failing-text">
        {words()}
      </Text>
    </Section>
  )
}

/** What the queue does now, for whoever changes how many go at a time. */
function AtThisPace(props: { queue: Queue; changed: boolean; atATime: number }) {
  const words = () => {
    const pace = paceOf(props.queue)
    const was = props.queue.rules?.atATime ?? 0
    if (!pace || pace.leave < 1) return null
    const now_ = `At ${was} at a time it does ${grouped(pace.leave)} a minute`
    if (props.changed) return `${now_}. What ${props.atATime} at a time does shows here once it is saved.`
    const at = clearAt(props.queue, now())
    const n = props.queue.waiting ?? 0
    if (!at) return `${now_}.`
    return `${now_}, and the ${grouped(n)} that ${plural(n, 'waits is', 'wait are')} gone at about ${whenText(clock(), at, now())}.`
  }
  return (
    <Show when={words()}>
      {(said) => (
        <Row gap={12} padding={[0, SIDE]} testTag="at-this-pace">
          <Icon name="clock" size={18} tone="muted" />
          <Text weight={1} tone="secondary">
            {said()}
          </Text>
        </Row>
      )}
    </Show>
  )
}
