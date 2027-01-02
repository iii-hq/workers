/**
 * One memory (M12): its words, how it is told, where it came from, what it
 * used to say, and the three things a person does with it.
 */

import {
  Avatar,
  Badge,
  Button,
  Card,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Diff,
  Divider,
  For,
  Icon,
  IconButton,
  iii,
  type JsonObject,
  ListRow,
  type NodeRef,
  Page,
  Row,
  Show,
  Spinner,
  Text,
  TextField,
  untrack,
  usePage,
} from '@iii-dev/native-ui'
import { bringBack, forAWeek, forget, move, pin, right } from '../actions'
import { type Shown, useShown } from '../hand'
import type { Memory } from '../model/api'
import { descending } from '../model/order'
import { dateText } from '../model/time'
import { capital, dayTime, ends, heard, keywords, namesWork, quote, spoken, subject, titleOf } from '../model/words'
import {
  copy,
  elsewhere,
  keyFrom,
  mark,
  memories,
  memory,
  moment,
  NOT_THERE,
  place,
  ready,
  sourceOf,
  toast,
  useOne,
  useWas,
  why,
} from '../store'
import {
  Answers,
  Body,
  Busy,
  Heading,
  learntAt,
  Meanwhile,
  Measure,
  Notice,
  openPage,
  Telling,
  useDraft,
  Waiting,
  written,
} from '../ui'
import { isAside, saysTheSame } from '../who'
import { begin, isWriting } from '../writing'

/** Rows of "Also about": the rest is a tap away in Find. */
const ALSO = 4

export function MemoryPage(props: { params: JsonObject }) {
  const page = usePage()
  const { m, none } = useOne(keyFrom(props.params))
  const editing = () => isWriting(m())
  // It can be opened to be changed, and before it is read.
  let edit = props.params.edit === true
  createEffect(() => {
    if (!edit || !m()) return
    edit = false
    begin(m() as Memory)
  })
  const alive = () => m() !== null && m()?.gone === null
  const shown = useShown(() => (m() ? [m() as Memory] : []))
  const draft = useDraft(m, shown.got)
  const about = () => (m() ? mark(m() as Memory) : '')
  return (
    <Page
      testTag="memory-page"
      title={m() ? titleOf(m() as Memory) : 'One memory'}
      subtitle={m() ? `Memory · ${place(m()?.bank ?? '').name}` : 'Memory'}
      actions={<More of={m()} />}
      top={<Notice />}
      bottom={
        <Measure>
          <Row gap={8} padding={[10, 16]} visible={m() !== null}>
            <Show when={editing()}>
              <Busy testTag="leave" kind="outline" offline large weight={1} act={draft.leave}>
                Leave it
              </Busy>
              <Busy
                testTag="save"
                kind="primary"
                large
                weight={1}
                visible={alive()}
                enabled={draft.able()}
                act={draft.save}
              >
                Save
              </Busy>
            </Show>
            <Show when={!editing() && alive()}>
              <Answers news={shown.news()} about={about()} got={shown.got} large>
                <Busy testTag="right" kind="primary" large weight={1} about={about()} act={() => right(m() as Memory)}>
                  That’s right
                </Busy>
                <Busy testTag="change" kind="outline" large weight={1} about={about()} act={() => begin(m() as Memory)}>
                  Change
                </Busy>
                <Busy
                  testTag="forget"
                  kind="outline"
                  large
                  weight={1}
                  about={about()}
                  act={() => forget(m() as Memory)}
                >
                  Forget
                </Busy>
              </Answers>
            </Show>
            <Show when={!alive()}>
              <Busy
                testTag="back-to"
                kind="outline"
                offline
                large
                weight={1}
                visible={!editing()}
                act={() => page.pop()}
              >
                Back to Memory
              </Busy>
              <Busy
                testTag="bring-back"
                kind="primary"
                large
                weight={1}
                visible={m()?.into === null}
                about={about()}
                act={() => bringBack(m() as Memory)}
              >
                Bring it back
              </Busy>
            </Show>
          </Row>
        </Measure>
      }
    >
      <Show when={ready()} fallback={<Waiting />}>
        <Show when={m()} fallback={<None why={none()} />}>
          {(m) => (
            <Body testTag="one">
              <Show when={editing()} fallback={<Words memory={m()} />}>
                <Column gap={12} padding={[20, 16]}>
                  <TextField
                    testTag="draft"
                    role="display"
                    lines={2}
                    autofocus={untrack(draft.asked) !== null}
                    value={draft.text()}
                    onChange={draft.setText}
                    placeholder="The new words"
                    error={draft.error()}
                  />
                  <Meanwhile draft={draft} />
                  <Changes before={m().text} after={draft.text().trim()} shown={!draft.clean()} />
                </Column>
              </Show>
              <Show when={!alive()}>
                <Left memory={m()} />
              </Show>
              <Show when={!editing()}>
                <Show when={alive()}>
                  <How memory={m()} shown={shown} />
                </Show>
                <CameFrom memory={m()} />
                <UsedToSay memory={m()} />
                <AlsoAbout memory={m()} />
              </Show>
              <Column height={20} />
            </Body>
          )}
        </Show>
      </Show>
    </Page>
  )
}

/** Not among the ones it tells: still being asked for, not there, or not to be had now. */
function None(props: { why: string | null }) {
  return (
    <Show when={props.why !== null} fallback={<Spinner testTag="loading" padding={32} />}>
      <Text testTag="not-here" tone="muted" padding={24} align="center">
        {!props.why || props.why === NOT_THERE
          ? 'This memory is not here any more.'
          : `Couldn’t read this memory: ${props.why}`}
      </Text>
    </Show>
  )
}

function More(props: { of: Memory | null }) {
  let button: NodeRef | undefined
  const open = async () => {
    const m = props.of
    if (!m) return
    const i = await iii.ui.actionMenu(button ?? null, {
      actions: [
        { label: 'Copy the words', icon: 'copy' },
        // The worker has another one under that.
        ...(isAside(m) ? [] : [{ label: 'Copy its id', icon: 'hash' }]),
      ],
    })
    if (i === 0) copy(m.text, 'Copied.')
    if (i === 1) copy(m.id, `Copied ${m.id.length > 12 ? `${m.id.slice(0, 8)}…` : m.id}.`)
  }
  return (
    <IconButton
      testTag="more"
      ref={(node) => {
        button = node
      }}
      icon="ellipsis"
      label="More"
      enabled={props.of !== null}
      onPress={() => void open()}
    />
  )
}

function Words(props: { memory: Memory }) {
  const m = () => props.memory
  const line = () => {
    if (m().gone !== null) return 'Not told to anybody'
    const until = ends(m().until, moment())
    return [heard(m(), moment(), true), until].filter(Boolean).join(', ')
  }
  return (
    <Column gap={8} padding={[20, 16, 0, 16]}>
      <Text testTag="words" role="display" selectable tone={m().gone !== null ? 'muted' : 'default'}>
        {m().text}
      </Text>
      <Text testTag="meta" role="small" tone="muted">
        {line()}
      </Text>
    </Column>
  )
}

/** Words shown of the ones that come, and of the ones that go. */
const WORDS = 12

/** What a change of words does: to the sentence, and to when it comes up. */
export function Changes(props: { before: string; after: string; shown: boolean }) {
  const before = createMemo(() => new Set(spoken(keywords(props.before))))
  const after = createMemo(() => new Set(spoken(keywords(props.after))))
  const plus = createMemo(() => [...after()].filter((w) => !before().has(w)))
  const less = createMemo(() => [...before()].filter((w) => !after().has(w)))
  return (
    <Column gap={10} visible={props.shown} testTag="changes">
      <Heading text="What changes" />
      <Diff kind="words" role="heading" before={props.before} after={props.after} />
      <Row gap={6} wrap align="center" visible={plus().length + less().length > 0}>
        <Text role="small" tone="muted">
          Comes up with
        </Text>
        <For each={plus().slice(0, WORDS)}>{(w) => <Badge variant="ok">{`+ ${w}`}</Badge>}</For>
        <Show when={plus().length > WORDS}>
          <Text role="small" tone="muted">{`and ${plus().length - WORDS} more`}</Text>
        </Show>
        <Show when={less().length}>
          <Text role="small" tone="muted">
            and no more with
          </Text>
        </Show>
        <For each={less().slice(0, WORDS)}>{(w) => <Badge variant="alert">{w}</Badge>}</For>
        <Show when={less().length > WORDS}>
          <Text role="small" tone="muted">{`and ${less().length - WORDS} more`}</Text>
        </Show>
      </Row>
    </Column>
  )
}

function Left(props: { memory: Memory }) {
  const into = () => (props.memory.into ? memory(`${props.memory.bank}/${props.memory.into}`) : null)
  const other = () => elsewhere(props.memory)
  const says = (): [how: string, more: string] => {
    const { memory: m } = props
    if (saysTheSame(into(), m)) return ['Another memory says the same now', 'Chats are told that one.']
    const when = dayTime(moment(), m.gone ?? 0)
    if (m.into) return [`Replaced ${when}`, 'Newer words took its place. No chat is told these any more.']
    if (other()) return [`Left here ${when}`, `The same words are told in ${other()}.`]
    return [
      `Forgotten ${when}`,
      'No chat is told it any more. It stays in Find, under Forgotten, in case you want it back.',
    ]
  }
  return (
    <Column gap={10} padding={[24, 16, 0, 16]}>
      <Card gap={6} testTag="left">
        <Text role="strong">{says()[0]}</Text>
        <Text tone="secondary">{says()[1]}</Text>
      </Card>
      <Show when={into()}>
        {(now) => (
          <ListRow
            testTag="into"
            titleLines={2}
            title={now().text}
            subtitle="What it says now"
            onPress={() => openPage(now())}
          />
        )}
      </Show>
    </Column>
  )
}

export function How(props: { memory: Memory; shown: Shown }) {
  const m = () => props.memory
  return (
    <Column gap={10} padding={[24, 16, 0, 16]}>
      <Heading text="How it is told" />
      <Telling
        about={mark(m())}
        enabled={!props.shown.news()}
        how={{ pinned: m().pinned, bank: m().bank, until: m().until, names: namesWork(m().text) }}
        words={spoken(keywords(m().text))}
        onWhen={(pinned) => pin(m(), pinned)}
        onWhere={(bank) => move(m(), bank)}
        onEnd={(week) => forAWeek(m(), week)}
      />
    </Column>
  )
}

function CameFrom(props: { memory: Memory }) {
  const [more, setMore] = createSignal(false)
  const m = () => props.memory
  const source = () => sourceOf(m())
  const said = createMemo(() => {
    const s = source()
    return s && !m().agent ? quote(s, m().text) : null
  })
  const title = () => m().title ?? source()?.title ?? null
  const rest = () => (source()?.lines ?? []).filter((line) => line.role !== 'notice')
  /** What there is to say when no sentence of the person is at hand. */
  const without = () => {
    if (m().agent) return written(m())
    if (!m().session) return 'You told it yourself.'
    const s = source()
    if (!s) return 'Reading the conversation…'
    if (s.missing === 'edited') return 'Its words were changed since, so the sentence it came from is not certain.'
    if (s.missing === 'session_not_found') return 'The conversation was deleted.'
    return s.lines.length ? 'It comes from what you said there.' : 'The conversation can’t be read now.'
  }
  const go = async () => {
    const id = m().session
    if (!id) return
    try {
      if (!(await iii.chat.open(id))) toast('That conversation is not here any more.')
    } catch (e) {
      toast(`Couldn’t open it: ${why(e)}`, 'error')
    }
  }
  return (
    <Column gap={10} padding={[24, 16, 0, 16]} testTag="from">
      <Heading text="Where it came from" aside={capital(dayTime(moment(), learntAt(m())))} />
      <Show
        when={more()}
        fallback={
          <Show
            when={said()}
            fallback={
              <Row gap={12} align="start">
                <Avatar icon={m().note ? 'bot' : 'user'} size={28} hue={m().note ? 'none' : 'blue'} />
                <Text testTag="without" weight={1} tone="secondary">
                  {without()}
                </Text>
              </Row>
            }
          >
            {(words) => <Said by="user" text={`“${words()}”`} />}
          </Show>
        }
      >
        <For each={rest()}>
          {(line) => <Said by={line.role} text={line.role === 'user' ? `“${line.text}”` : line.text} />}
        </For>
      </Show>
      <Row gap={8} align="center" visible={m().session !== null}>
        <Icon name="message-circle" size={16} />
        <Text
          testTag="session"
          weight={1}
          role="small"
          tone={title() ? 'accent' : 'muted'}
          maxLines={1}
          onPress={() => void go()}
        >
          {title() ?? 'Open the conversation'}
        </Text>
        <Button testTag="read-more" kind="ghost" small visible={rest().length > 1} onPress={() => setMore((on) => !on)}>
          {more() ? 'Less' : 'Read more of it'}
        </Button>
      </Row>
    </Column>
  )
}

function Said(props: { by: string; text: string }) {
  const you = () => props.by === 'user'
  return (
    <Row gap={12} align="start">
      <Avatar
        icon={you() ? 'user' : 'bot'}
        size={28}
        hue={you() ? 'blue' : 'none'}
        a11yLabel={you() ? 'You' : 'The agent'}
      />
      <Text weight={1} selectable tone={you() ? 'default' : 'secondary'}>
        {props.text}
      </Text>
    </Row>
  )
}

/** When it began to say `old`: a rewording keeps the day it was first learnt, so it is when the words before it left. */
const began = (old: Memory, was: readonly Memory[]): number =>
  Math.max(old.first, ...was.filter((b) => b.into === old.id && b.first === old.first).map((b) => b.gone ?? 0))

export function UsedToSay(props: { memory: Memory }) {
  const was = useWas(() => props.memory)
  return (
    <Column gap={4} padding={[24, 16, 0, 16]} visible={was().length > 0} testTag="was">
      <Heading text="It used to say" aside={was().length > 1 ? 'Newest first' : null} />
      <For each={was()}>
        {(old) => (
          <Column>
            <Row gap={12} align="start" padding={[10, 0]}>
              <Text role="small" tone="muted" width={52}>
                {dateText(moment().clock, began(old, was()), moment().now)}
              </Text>
              <Text weight={1} tone="secondary">
                {old.text}
              </Text>
            </Row>
            <Divider />
          </Column>
        )}
      </For>
    </Column>
  )
}

export function AlsoAbout(props: { memory: Memory; onPick?: (m: Memory) => void }) {
  const about = () => subject(props.memory)
  const others = createMemo(() => {
    const [what, { key }] = [about(), props.memory]
    if (what === null) return []
    const others = memories().filter((m) => m.about.includes(what) && m.key !== key)
    const recent = descending(others, (m) => m.last)
    return descending(recent, (m) => m.said).slice(0, ALSO)
  })
  return (
    <Column padding={[24, 0, 0, 0]} visible={others().length > 0} testTag="also">
      <Column padding={[0, 16, 6, 16]}>
        <Heading text={`Also about ${about()}`} />
      </Column>
      <For each={others()}>
        {(m) => (
          <ListRow
            testTag={`also:${m.key}`}
            hue={place(m.bank).hue}
            title={m.text}
            titleLines={2}
            subtitle={heard(m, moment())}
            chevron
            onPress={() => (props.onPick ?? openPage)(m)}
          />
        )}
      </For>
    </Column>
  )
}
