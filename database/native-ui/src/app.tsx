/**
 * What the Chat shows for the rows of a query that the agent says are the answer (`show` of `database::query`): bars
 * when they are how many of a few things, else a small table, or one row's columns under each other. It shows what the
 * call answered and asks the database nothing. Columns that look private are hidden: a credential's for good, a
 * person's until somebody asks, on their own screen and only while they look.
 *
 * Published by src/native_ui.rs as database/native.js; it needs catalogue 10.
 */

import {
  Band,
  Box,
  Button,
  Chip,
  Column,
  createMemo,
  createSignal,
  Divider,
  defineApp,
  defineMessage,
  For,
  Head,
  iii,
  type JSX,
  onCleanup,
  Page,
  Row,
  Show,
  Text,
  useMessage,
} from '@iii-dev/native-ui'
import {
  type Answer,
  amount,
  answerOf,
  type Cell,
  COLUMNS,
  copied,
  latest,
  listed,
  NARROW_COLUMNS,
  restOf,
  words,
} from './rows'

const WIDE = 420
const HIDDEN = 'Hidden'

/** Each thing with how many of it, as long as its share of the most. */
function Bars(props: { answer: Answer; lengths: number[]; wide: boolean }) {
  const name = () => props.answer.columns.findIndex((c) => !c.number)
  const most = () => Math.max(...props.lengths)
  return (
    <Column gap={10} testTag="bars">
      <For each={props.answer.rows}>
        {(row, i) => (
          <Row gap={12} align="center">
            <Text width={props.wide ? 122 : 88} maxLines={1}>
              {row[name()] || '–'}
            </Text>
            <Row weight={1}>
              <Band weight={props.lengths[i()] / most()} height={26} />
              <Box weight={1 - props.lengths[i()] / most()} />
            </Row>
            <Text role="code" width={56} align="end" maxLines={1}>
              {amount(row[1 - name()] || '0')}
            </Text>
          </Row>
        )}
      </For>
    </Column>
  )
}

/** A cell: what is in it, or that it isn't shown. */
function Value(props: { cell: Cell; veiled: boolean; personal: boolean; lines?: number; end?: boolean }) {
  const veiled = () => props.cell === 0 || (props.veiled && props.cell !== null)
  return (
    <Text
      weight={1}
      maxLines={props.lines ?? 1}
      align={props.end ? 'end' : 'start'}
      tone={veiled() || props.cell === null ? 'faint' : 'default'}
      still={props.personal && props.cell ? HIDDEN : undefined}
    >
      {veiled() ? HIDDEN : props.cell || '–'}
    </Text>
  )
}

function One(props: { answer: Answer; wide: boolean; children?: JSX.Element }) {
  const a = () => props.answer
  const single = () => a().rows.length === 1 && a().count === 1 && !a().most
  /** The columns in sight, by their place. */
  const seen = createMemo(() => {
    const all = a().columns.map((_, i) => i)
    return single() ? all : all.slice(0, props.wide ? COLUMNS : NARROW_COLUMNS)
  })
  const [asked, setAsked] = createSignal(false)
  const veiled = (i: number) => a().columns[i].personal !== null && !asked()
  const personal = () => [...new Set(seen().flatMap((i) => a().columns[i].personal ?? []))]
  const rest = () => restOf(a(), seen().length)

  const [done, setDone] = createSignal(false)
  let timer: ReturnType<typeof setTimeout> | undefined
  onCleanup(() => clearTimeout(timer))
  const copy = async () => {
    const open = seen().filter((i) => !a().columns[i].secret && !veiled(i))
    await iii.clipboard.writeText(copied(a(), open))
    setDone(true)
    clearTimeout(timer)
    timer = setTimeout(() => setDone(false), 2000)
  }
  const cell = (row: Cell[], i: number, more: { lines?: number; end?: boolean } = {}) => (
    <Value cell={row[i]} veiled={veiled(i)} personal={a().columns[i].personal !== null} {...more} />
  )
  return (
    <Column gap={0}>
      {/* With no title of its own the head says who answers, Database: what the rows are called is the agent's word. */}
      <Head testTag="head">
        <Button small icon="copy" testTag="copy" onPress={copy}>
          {done() ? 'Copied' : 'Copy'}
        </Button>
      </Head>
      <Column padding={[4, 14, 14, 14]} gap={0}>
        {props.children}
        <Show
          when={a().bars}
          fallback={
            <Show
              when={single()}
              fallback={
                <Column gap={0} testTag="table">
                  <Row gap={14} padding={[0, 0, 8, 0]}>
                    <For each={seen()}>
                      {(i) => (
                        <Text
                          weight={1}
                          role="small"
                          tone="muted"
                          maxLines={1}
                          align={a().columns[i].number ? 'end' : 'start'}
                        >
                          {a().columns[i].title}
                        </Text>
                      )}
                    </For>
                  </Row>
                  <For each={a().rows}>
                    {(row) => (
                      <Column gap={0}>
                        <Divider />
                        <Row gap={14} padding={[8, 0]}>
                          <For each={seen()}>{(i) => cell(row, i, { end: a().columns[i].number })}</For>
                        </Row>
                      </Column>
                    )}
                  </For>
                </Column>
              }
            >
              <Column gap={8} testTag="fields">
                <For each={seen()}>
                  {(i) => (
                    <Row gap={14}>
                      <Text width={props.wide ? 150 : 104} tone="muted" maxLines={1}>
                        {a().columns[i].title}
                      </Text>
                      {cell(a().rows[0], i, { lines: 2 })}
                    </Row>
                  )}
                </For>
              </Column>
            </Show>
          }
        >
          {(lengths) => <Bars answer={a()} lengths={lengths()} wide={props.wide} />}
        </Show>
        <Show when={rest() || personal().length}>
          <Row gap={12} align="center" padding={[10, 0, 0, 0]} testTag="foot">
            <Text weight={1} role="small" tone="muted" maxLines={2} testTag="rest">
              {rest()}
            </Text>
            <Show when={personal().length}>
              <Button small testTag="ask" onPress={() => setAsked(!asked())}>
                {`${asked() ? 'Hide' : 'Show'} ${listed(personal())}`}
              </Button>
            </Show>
          </Row>
        </Show>
      </Column>
    </Column>
  )
}

const rows = defineMessage({
  id: 'rows',
  of: ['database::query'],
  params: answerOf,
  text: words,
  view: () => {
    const m = useMessage<typeof rows>()
    const answers = createMemo(() => latest(m.items()))
    const [picked, setPicked] = createSignal<string | null>(null)
    // The last one, until the person picks another: what an agent finds last is what it was after.
    const shown = createMemo(() => answers().find((a) => a.title === picked()) ?? answers()[answers().length - 1])
    return (
      <Show when={shown()} keyed>
        {(answer: Answer) => (
          <One answer={answer} wide={m.width() >= WIDE}>
            <Show
              when={answers().length > 1}
              fallback={
                <Text role="strong" maxLines={2} padding={[0, 0, 10, 0]} testTag="title">
                  {answer.title}
                </Text>
              }
            >
              <Row wrap gap={6} padding={[0, 0, 12, 0]} testTag="titles">
                <For each={answers()}>
                  {(a) => <Chip text={a.title} selected={a === answer} onPress={() => setPicked(a.title)} />}
                </For>
              </Row>
            </Show>
          </One>
        )}
      </Show>
    )
  },
})

defineApp({ pages: { root: () => <Page title="Database" /> }, messages: [rows] })
