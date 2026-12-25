/**
 * What it knows (M11 A): the memories of a place as a book, what was said
 * more set bigger, its rules word for word, and the way to what is new, to
 * one more, and to what a chat would be told.
 */

import {
  Badge,
  Button,
  Card,
  Chart,
  Chip,
  Column,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  Icon,
  IconButton,
  iii,
  type JSX,
  Markdown,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  type TextRole,
  untrack,
} from '@iii-dev/native-ui'
import { useKept } from '../hand'
import { type Sends, stopped, wrong } from '../model/goes'
import { descending } from '../model/order'
import { count } from '../model/time'
import { ends, heard } from '../model/words'
import {
  countOf,
  DAYS,
  journal,
  lastDays,
  learntOn,
  memories,
  memoriesOf,
  moment,
  place,
  places,
  ready,
  ruleCount,
  rulesOf,
  sends,
  settings,
  unread,
  untold,
  useJournal,
} from '../store'
import { useQuestions } from '../tidying'
import {
  drawn,
  Heading,
  Measure,
  Notice,
  Open,
  openPage,
  ROWS,
  Unread,
  useHeld,
  useOpened,
  useRising,
  Waiting,
} from '../ui'
import { stillGone, type Who } from '../who'
import { isOpen, NOT_SAVED, unsaved } from '../writing'
import { Amiss, Goings, WhereItGoes } from './where'

/** Said more, set bigger. */
export const sizeOf = (said: number): TextRole =>
  said > 4 ? 'display' : said === 4 ? 'title' : said === 3 ? 'heading' : said === 2 ? 'strong' : 'body'
/** Its letters, where the role's are not the step: said five times is not yet as large as six. */
export const lettersOf = (said: number): number | undefined =>
  said > 6 ? 32 : said === 6 ? 29 : said === 5 ? 23 : undefined

const [chosen, setChosen] = createSignal<string | null>(null)
/** The place whose memories are on screen. */
export const shown = () => {
  const all = places()
  return all.find((p) => p.bank === chosen()) ?? all[0] ?? null
}

export const newMemory = (bank?: string): void => {
  void iii.nav.push('new', bank ? { bank } : {})
}

export const actions = (): JSX.Element => [
  <IconButton
    testTag="find"
    icon="search"
    label="Find a memory"
    enabled={ready()}
    onPress={() => void iii.nav.push('find')}
  />,
  <IconButton testTag="new" icon="plus" label="Tell it something" onPress={() => newMemory(shown()?.bank)} />,
]

export const totals = (): string | null => {
  if (!ready()) return null
  const rules = ruleCount()
  return `${count(memories().length + unread(), 'memory', 'memories')}${rules ? `, ${count(rules, 'rule')}` : ''}`
}

export function BookPage() {
  useJournal()
  return (
    <Page
      testTag="memory"
      title="Memory"
      subtitle={totals()}
      actions={actions()}
      top={
        <>
          <Notice />
          <Amiss />
        </>
      }
      bottom={<AskField />}
    >
      <WhereItGoes />
      <Show when={ready()} fallback={<Waiting />}>
        <Show when={memories().length || ruleCount() || unsaved().size} fallback={<Nothing />}>
          <Book />
        </Show>
      </Show>
    </Page>
  )
}

export function Nothing() {
  /** Above says why, and is the way to change it. */
  const amiss = () => sends() !== null && wrong(sends() as Sends) !== null
  const learns = () => {
    if (!settings().learns) return 'It is set not to learn from chats, so it knows only what you tell it here.'
    const learning = sends()?.learning
    if (untold()) return 'It can’t tell whether it learns from chats now. You can tell it something here.'
    return learning && stopped(learning)
      ? 'It is not learning from new chats now. You can tell it something here.'
      : 'As you chat, it keeps what you say about yourself and your work. You can also tell it something here.'
  }
  return (
    <>
      <EmptyState
        testTag="empty"
        icon="brain"
        title="It knows nothing yet"
        description={learns()}
        actions={
          <Button testTag="empty-new" small icon="plus" onPress={() => newMemory()}>
            Tell it something
          </Button>
        }
      />
      <Show when={!amiss()}>
        <Measure>
          <Column padding={16}>
            <Goings />
          </Column>
        </Measure>
      </Show>
    </>
  )
}

/** The way to what a chat would be told, drawn as the question it is. Over the keyboard there is only room for an editor. */
function AskField() {
  return (
    <Column padding={[10, 16]} visible={ready() && memories().length > 0 && !isOpen()}>
      <Card testTag="ask" onPress={() => void iii.nav.push('ask', { bank: shown()?.bank ?? '' })}>
        <Row gap={10} align="center">
          <Icon name="message-circle-question-mark" size={18} />
          <Text role="large" tone="muted" maxLines={1} weight={1}>
            What will it be told if I ask…
          </Text>
        </Row>
      </Card>
    </Column>
  )
}

/** What came today and what is worth a look, over the last two weeks. */
export function NewToday() {
  const { count: asked } = useQuestions()
  const days = () => lastDays(DAYS)
  const today = () => days()[days().length - 1]?.learnt ?? 0
  const line = () => {
    const n = asked()
    return n ? `${today() ? 'and ' : ''}${n} to look at` : 'The last two weeks'
  }
  return (
    <Card testTag="today" onPress={() => void iii.nav.push('week')}>
      <Row gap={12} align="center">
        <Column weight={1}>
          <Text role="strong" maxLines={1} text={today() ? `${today()} new today` : 'Nothing new today'} />
          <Text role="small" tone="muted" maxLines={1} text={line()} />
        </Column>
        <Chart
          testTag="today-bars"
          kind="bar"
          width={112}
          height={32}
          zeros
          a11yLabel="Learnt a day, the last 14 days"
          series={days().map((d) => d.learnt)}
          tones={days().map((_, i) => (i === days().length - 1 ? 'success' : 'faint'))}
        />
        <Icon name="chevron-right" />
      </Row>
    </Card>
  )
}

function Book() {
  const opened = useOpened()
  const [most, setMost] = createSignal(ROWS)
  const bank = () => shown()?.bank ?? ''
  /** One that left with words begun for it has its row still, till they are saved or left. */
  const left = () => stillGone([]).filter((m) => m.bank === bank())
  const all = createMemo(() =>
    descending(
      descending([...memoriesOf(bank()), ...left()], (m) => m.last),
      (m) => m.said,
    ),
  )
  const some = createMemo(() => drawn(all(), most()))
  const rows = useRising(some, bank)
  const keys = useHeld(() => all().slice(0, rows()), opened)
  const pick = (to: string) => {
    if (to === untrack(bank)) return
    opened.close()
    setMost(ROWS)
    setChosen(to)
  }
  return (
    <Scroll testTag="book" weight={1}>
      <Column padding={[14, 16, 0, 16]}>
        <NewToday />
      </Column>
      <Scroll axis="horizontal" gap={8} padding={[14, 16, 0, 16]} testTag="places">
        <For each={places()}>
          {(p) => (
            <Chip
              testTag={`place:${p.bank}`}
              hue={p.hue}
              selected={p.bank === bank()}
              a11yLabel={`${p.name}, ${count(countOf(p.bank), 'memory', 'memories')}`}
              onPress={() => pick(p.bank)}
            >
              {`${p.name}  ${countOf(p.bank)}`}
            </Chip>
          )}
        </For>
      </Scroll>
      <Column padding={[18, 16, 2, 16]}>
        <Heading testTag="about" text={place(bank()).about} aside={all().length > 1 ? 'Said more, set bigger' : null} />
      </Column>
      <For each={keys()}>{(who) => <BookRow id={who} opened={opened} />}</For>
      <Text tone="muted" padding={16} visible={!all().length} testTag="none-here">
        {`Nothing about ${bank() === places()[0]?.bank ? 'you' : place(bank()).name} yet.`}
      </Text>
      <Row justify="center" padding={16} visible={all().length > some()}>
        <Button testTag="more" kind="ghost" small onPress={() => setMost((n) => n + ROWS)}>
          {`${count(all().length - some(), 'more memory', 'more memories')}`}
        </Button>
      </Row>
      <Unread count={countOf(bank()) - memoriesOf(bank()).length} visible={all().length <= some()} />
      <Column gap={8} padding={[22, 16, 20, 16]} testTag="rules">
        <Heading text="Rules, word for word" aside={place(bank()).rules} />
        <Show
          when={rulesOf(bank()).length}
          fallback={
            <Text tone="muted" testTag="no-rules">
              No rules here yet.
            </Text>
          }
        >
          <For each={rulesOf(bank())}>{(rule) => <Markdown dense selectable text={rule} />}</For>
        </Show>
      </Column>
      <Column padding={[2, 16, 20, 16]}>
        <Goings />
      </Column>
    </Scroll>
  )
}

function BookRow(props: { id: Who; opened: ReturnType<typeof useOpened> }) {
  const m = useKept(() => props.id)
  return (
    <Show when={m()}>
      {(m) => {
        const toggle = () => props.opened.toggle(m())
        const isNew = () => {
          const today = journal()?.days.slice(-1)[0]?.start ?? Number.POSITIVE_INFINITY
          return m().said === 1 && learntOn(m()) >= today
        }
        return (
          <Column testTag={`row:${m().key}`}>
            <Column gap={4} padding={[12, 16, 13, 16]}>
              <Text
                testTag={`text:${m().key}`}
                width={-1}
                role={sizeOf(m().said)}
                size={lettersOf(m().said)}
                onPress={toggle}
                onLongPress={() => openPage(m())}
              >
                {m().text}
              </Text>
              <Row gap={8} align="center">
                <Text role="small" tone="muted" maxLines={1} onPress={toggle}>
                  {unsaved().has(m().key) ? NOT_SAVED : heard(m(), moment())}
                </Text>
                <Badge visible={m().pinned}>in every chat</Badge>
                <Badge variant="ok" visible={isNew()}>
                  new
                </Badge>
                <Badge variant="warn" visible={m().until !== null}>
                  {ends(m().until, moment()) ?? ''}
                </Badge>
              </Row>
              <Show when={props.opened.is(m())}>
                <Open memory={m()} opened={props.opened} all={() => openPage(m())} />
              </Show>
            </Column>
            <Divider />
          </Column>
        )
      }}
    </Show>
  )
}
