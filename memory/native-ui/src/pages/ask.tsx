/**
 * What a chat would be told (M11 C): the person asks as they would, and sees
 * the lines that would reach the agent, why each, and what was left out.
 */

import {
  Button,
  Card,
  Chip,
  Column,
  createMemo,
  Divider,
  For,
  Icon,
  IconButton,
  iii,
  type JsonObject,
  Markdown,
  Meter,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { pin } from '../actions'
import { type Asking, asked, questions, readBy, starts, useAsking } from '../asking'
import { type LeftOut, type Matched, type Memory, type Preview, type Told, WEEK_TAG } from '../model/api'
import { modelName, THERE } from '../model/goes'
import { count, grouped } from '../model/time'
import { shown, sizeOf, through, whyNot } from '../model/told'
import { capital, heard } from '../model/words'
import { copy, embedder, mark, memory, moment, place, ready, rulesOf, sends, settings, whatIs } from '../store'
import { Body, Busy, Heading, Measure, Notice, Open, type Opened, openPage, useHeld, useOpened, Waiting } from '../ui'

export function AskPage(props: { params: JsonObject }) {
  const asking = useAsking(typeof props.params.bank === 'string' ? props.params.bank : '', () =>
    typeof props.params.question === 'string' ? props.params.question : '',
  )
  const opened = useOpened()
  return (
    <Page
      testTag="ask-page"
      title="What it would be told"
      subtitle={ready() ? from(asking.bank()) : null}
      actions={<IconButton testTag="new" icon="plus" label="Tell it something" onPress={() => tell(asking)} />}
      top={
        <>
          <Notice />
          <Show when={ready()}>
            <Measure>
              <Column gap={10} padding={[14, 16, 12, 16]}>
                <Question asking={asking} />
                <Tried asking={asking} />
                <From asking={asking} />
              </Column>
            </Measure>
            <Divider />
          </Show>
        </>
      }
      bottom={
        <Show when={asking.told()}>
          {(p) => (
            <Row gap={8} align="center" padding={[10, 16]}>
              <Text testTag="fits" role="small" tone={whole(p()) ? 'muted' : 'warning'} weight={1}>
                {fits(p())}
              </Text>
              <Copy told={p()} />
            </Row>
          )}
        </Show>
      }
    >
      <Show when={ready()} fallback={<Waiting />}>
        <Body testTag="told-body">
          <Failed asking={asking} />
          <Show when={asking.told()}>
            {(p) => (
              <>
                <Size asking={asking} told={p()} />
                <Because asking={asking} told={p()} opened={opened} />
                <Close told={p()} opened={opened} />
                <Always bank={asking.bank()} told={p()} />
              </>
            )}
          </Show>
          <Column height={20} />
        </Body>
      </Show>
    </Page>
  )
}

const from = (bank: string): string => {
  const p = place(bank)
  return p.kind === 'you' ? 'As a new chat without a repository' : `As a new chat in ${p.name}`
}

export const tell = (asking: Asking): void => {
  void iii.nav.push('new', { bank: asking.bank() })
}

export function Question(props: { asking: Asking }) {
  const ask = () => {
    asked(props.asking.text())
    props.asking.mean()
  }
  return (
    <>
      <TextField
        testTag="question"
        leadingIcon="message-circle-question-mark"
        placeholder="What would you ask it?"
        clearable
        imeAction="search"
        value={props.asking.text()}
        onChange={props.asking.setText}
        onSubmit={ask}
      />
      <How asking={props.asking} ask={ask} />
    </>
  )
}

/** How the question is looked for, and whom it goes to when it is asked by its meaning. */
function How(props: { asking: Asking; ask: () => void }) {
  const silent = () => props.asking.meant() && !props.asking.waiting() && props.asking.told()?.meaning === false
  const line = () => {
    const model = embedder()
    if (!settings().words) {
      return props.asking.meant()
        ? 'It went to the model that compares meanings too.'
        : 'Enter asks it. This worker also sends it to the model that compares meanings.'
    }
    if (!model) return alone()
    const name = modelName(model.model)
    const at = `${name}${model.provider ? ` at ${model.provider}` : ''}`
    if (silent()) return `${model.provider ? name : capital(name)} did not answer, so this is by words alone.`
    if (props.asking.meant()) {
      return `By words and by meaning, ${model.here ? `with ${name} on this engine` : `through ${at}`}.`
    }
    return `By words, as you type. By meaning, ${model.here ? `${name} compares it on this engine` : `it goes to ${at}`}.`
  }
  /** Nobody compares by meaning: why, when the worker says it. */
  const alone = () => {
    const state = sends()?.meaning.state
    if (state === 'off') return 'It is set to go by words alone.'
    if (state === 'unavailable') return 'By words alone: no model that compares meanings can be used now.'
    if (state !== 'blocked') return ''
    return `By words alone: it may use only models on ${THERE}, and none there compares meanings.`
  }
  const press = () => {
    if (silent()) props.asking.again()
    else props.ask()
  }
  return (
    <Row gap={8} align="center" visible={line() !== ''} testTag="how">
      <Text role="small" tone="muted" weight={1}>
        {line()}
      </Text>
      <Button
        testTag="by-meaning"
        kind="ghost"
        small
        visible={
          props.asking.text().trim() !== '' &&
          (embedder() !== null || !settings().words) &&
          (!props.asking.meant() || silent())
        }
        onPress={press}
      >
        {!settings().words ? 'Ask it' : silent() ? 'Try again' : 'By meaning'}
      </Button>
    </Row>
  )
}

/** The last questions tried here. */
export function Tried(props: { asking: Asking }) {
  return (
    <Scroll axis="horizontal" gap={8} visible={questions().length > 0} testTag="tried">
      <For each={questions()}>
        {(q) => (
          <Chip
            testTag={`tried:${q}`}
            selected={q === props.asking.text().trim()}
            onPress={() => props.asking.setText(q)}
          >
            {q}
          </Chip>
        )}
      </For>
    </Scroll>
  )
}

/** Where the chat would start: what it reads depends on it. */
export function From(props: { asking: Asking }) {
  return (
    <Scroll axis="horizontal" gap={8} visible={starts().length > 1} testTag="from" a11yLabel="Asked from">
      <For each={starts()}>
        {(p) => (
          <Chip
            testTag={`from:${p.bank}`}
            hue={p.hue}
            selected={p.bank === props.asking.bank()}
            onPress={() => props.asking.setBank(p.bank)}
          >
            {p.kind === 'you' ? 'No repository' : p.name}
          </Chip>
        )}
      </For>
    </Scroll>
  )
}

export function Failed(props: { asking: Asking }) {
  return (
    <Show when={props.asking.error()}>
      <Text testTag="ask-error" tone="warning" padding={16}>
        {`Couldn’t try it: ${props.asking.error()}`}
      </Text>
    </Show>
  )
}

const rulesFor = (bank: string): string[] => readBy(bank).flatMap((b) => [...rulesOf(b)])
const pinnedOf = (p: Preview): Told[] => p.told.filter((t) => t.memory.pinned)
const askedFor = (p: Preview): Told[] => p.told.filter((t) => !t.memory.pinned)

/** The ones of the question that took every place it has, beside which others were left out. */
const full = (p: Preview): boolean => p.leftOut.some((l) => l.why === 'limit')
const whole = (p: Preview): boolean => p.injects && !p.cut && !p.unpinned && !p.leftOut.some((l) => l.why === 'budget')
/** Whether all of it is told, or what was cut. */
export function fits(p: Preview): string {
  if (!p.injects) return 'Memories are off here: a chat is told only the rules.'
  const cut = [
    p.cut ? 'The rules were too long, and were cut.' : '',
    p.unpinned ? `${count(p.unpinned, 'pinned memory', 'pinned memories')} had no room.` : '',
    p.leftOut.some((l) => l.why === 'budget') ? 'Some memories had no room.' : '',
  ].filter(Boolean)
  return (
    cut.join(' ') ||
    (full(p) ? 'The closest took every place. Nothing else was cut.' : 'Everything fits. Nothing was cut.')
  )
}

export const exact = (p: Preview): string => [p.section.trim(), p.message.trim()].filter(Boolean).join('\n\n')

export function Copy(props: { told: Preview }) {
  return (
    <Button
      testTag="copy"
      kind="outline"
      small
      icon="copy"
      enabled={exact(props.told) !== ''}
      onPress={() => copy(exact(props.told), 'Copied, word for word.')}
    >
      Copy the exact text
    </Button>
  )
}

/** How much it is, and of what. */
export function Size(props: { asking: Asking; told: Preview }) {
  const size = createMemo(() => sizeOf(props.told, rulesFor(props.asking.bank())))
  const lines = () => props.told.told.length
  const head = () => {
    const n = askedFor(props.told).length
    if (!props.asking.query())
      return lines() ? `Every chat is told ${count(lines(), 'memory', 'memories')}` : 'Every chat gets the rules'
    return n ? `It will be told ${count(lines(), 'memory', 'memories')}` : 'No memory comes up for this'
  }
  return (
    <Column gap={10} padding={[16, 16, 14, 16]} testTag="size">
      <Row gap={8} align="center">
        <Text testTag="head" role="title" weight={1}>
          {head()}
        </Text>
        <Text role="codeSmall" tone="muted">
          {`~${grouped(size().all)} tokens`}
        </Text>
      </Row>
      <Meter
        testTag="parts"
        legend
        values={[size().works, size().rules, size().always, size().asked]}
        labels={['How it works', 'Rules', 'In every chat', 'Because you asked']}
        tones={['dim', 'accent', 'faint', 'default']}
        hues={['none', 'none', 'none', 'blue']}
        a11yLabel="What it is made of, in tokens"
      />
    </Column>
  )
}

export function Because(props: { asking: Asking; told: Preview; opened: Opened }) {
  const lines = () => askedFor(props.told)
  // One that is still told is where the answer puts it: this list, or the ones that came close.
  const opened = { ...props.opened, at: () => (memory(props.opened.at()) ? '' : props.opened.at()) }
  const keys = useHeld(() => lines().map((t) => t.memory.key), opened)
  const none = () => {
    const { meaning, leftOut } = props.told
    if (!props.told.injects) return 'Memories are off here, so no question brings one.'
    if (!props.asking.query()) return 'Type a question, and the memories that join it show here.'
    if (leftOut.some((l) => l.why !== 'one_word' && l.why !== 'weak')) {
      return 'The ones that share its words are not told. Each says why below.'
    }
    const only = 'so the agent is told only what goes in every chat.'
    if (meaning) return `No memory shares two words with this, or means the same, ${only}`
    return embedder() && !props.asking.meant()
      ? 'No memory shares two words with this. By meaning, one that says it in others may still come up.'
      : `No memory shares two words with this, ${only} They are compared by their words alone: one that says it in others does not come up.`
  }
  return (
    <Column testTag="because">
      <Column padding={[4, 16, 8, 16]}>
        <Heading text="Because you asked this" aside={lines().length > 1 ? 'In this order' : null} />
      </Column>
      <Column gap={8} padding={[0, 16]}>
        <For each={keys()}>
          {(key, i) => (
            <Line
              key={key}
              no={i() + 1}
              find={() => lines().find((t) => t.memory.key === key) ?? null}
              opened={props.opened}
            />
          )}
        </For>
        <Column gap={10} visible={!lines().length} padding={[2, 0, 8, 0]} testTag="nothing">
          <Text tone="muted">{none()}</Text>
          <Row visible={props.asking.query() !== ''}>
            <Button testTag="tell" kind="outline" small icon="plus" onPress={() => tell(props.asking)}>
              Tell it something about this
            </Button>
          </Row>
        </Column>
      </Column>
    </Column>
  )
}

/** One line that is told, or that is close: its words, the ones of the question strong. */
function Line(props: { key: string; no?: number; find: () => (Told & { why?: LeftOut }) | null; opened: Opened }) {
  const line = createMemo<(Told & { why?: LeftOut }) | null>((last) => props.find() ?? last, null)
  const now = createMemo<Memory | null>(
    (last) => whatIs(props.key, last ?? line()?.memory) ?? line()?.memory ?? null,
    null,
  )
  const meta = (m: Memory, by: readonly Matched[], why?: LeftOut) =>
    [place(m.bank).name, why ? whyNot(why, by) : (through(by) ?? heard(m, moment()))].join(' · ')
  return (
    <Show when={line()}>
      {(line) => (
        <Show when={now()}>
          {(m) => (
            <Card
              testTag={`line:${props.key}`}
              selected={props.opened.is(m())}
              onPress={() => props.opened.toggle(m())}
            >
              <Row gap={12} align="start">
                <Show when={props.no} fallback={<Icon name="minus" size={16} tone="faint" />}>
                  <Text role="code" tone="accent">
                    {String(props.no)}
                  </Text>
                </Show>
                <Column weight={1} gap={2}>
                  <Markdown text={shown({ memory: m(), by: line().by })} />
                  <Text role="small" tone="muted">
                    {meta(m(), line().by, line().why)}
                  </Text>
                  <Show when={props.opened.is(m())}>
                    <Open memory={m()} opened={props.opened} all={() => openPage(m())}>
                      <Busy
                        testTag={`always:${props.key}`}
                        kind="outline"
                        visible={line().why !== undefined && !m().pinned && !m().tags.includes(WEEK_TAG)}
                        about={mark(m())}
                        act={() => pin(m(), true, { said: 'Every chat is told it from now on.' })}
                      >
                        In every chat
                      </Busy>
                    </Open>
                  </Show>
                </Column>
              </Row>
            </Card>
          )}
        </Show>
      )}
    </Show>
  )
}

/** The worker answers this many of them at most. */
const MOST_LEFT = 20

/** Close to the question and not told, each with why. */
export function Close(props: { told: Preview; opened: Opened }) {
  const lines = () => props.told.leftOut.slice(0, 6)
  const more = () => props.told.leftOut.length - lines().length
  return (
    <Column visible={lines().length > 0} testTag="close">
      <Column padding={[20, 16, 8, 16]}>
        <Heading text="Close, but not told" />
      </Column>
      <Column gap={8} padding={[0, 16]}>
        <For each={lines().map((t) => t.memory.key)}>
          {(key) => (
            <Line key={key} find={() => lines().find((t) => t.memory.key === key) ?? null} opened={props.opened} />
          )}
        </For>
        <Text role="small" tone="muted" testTag="closer" visible={more() > 0}>
          {`${more()}${props.told.leftOut.length === MOST_LEFT ? ' or more' : ''} others were close too.`}
        </Text>
      </Column>
    </Column>
  )
}

export function Always(props: { bank: string; told: Preview }) {
  const rules = () => rulesFor(props.bank)
  const pins = () => pinnedOf(props.told)
  return (
    <Column gap={10} padding={[22, 16, 0, 16]} testTag="always">
      <Heading text="In every chat" aside="Whatever you ask" />
      <For each={pins()}>
        {(t) => (
          <Row gap={12} align="start">
            <Icon name="check" size={16} />
            <Text weight={1} tone="secondary" onPress={() => openPage(t.memory)}>
              {t.memory.text}
            </Text>
          </Row>
        )}
      </For>
      <For each={rules()}>
        {(rule) => (
          <Row gap={12} align="start">
            <Icon name="check" size={16} />
            <Markdown weight={1} dense text={rule} />
          </Row>
        )}
      </For>
      <Text tone="muted" visible={!pins().length && !rules().length}>
        No rules, and no memory told in every chat.
      </Text>
    </Column>
  )
}
