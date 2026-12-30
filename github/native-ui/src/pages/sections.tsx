/** What waits, a section for each repository, and the next steps to pick from: the same on a phone and on a wide page. */

import {
  Avatar,
  Chip,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  EmptyState,
  For,
  type Hue,
  Icon,
  IconButton,
  type JSX,
  List,
  ListRow,
  lastPerKey,
  Meter,
  Row,
  Scroll,
  Text,
  TextField,
  Timestamp,
  type Tone,
} from '@iii-dev/native-ui'
import { cardMenu, openRepo } from '../actions'
import { type Card, keyOf, type Person, type Problem } from '../model/api'
import { nameOf, notRead, pipelineSaid, type Step, shortRepo, stepOf, ticksOf, why } from '../model/say'
import { fold, isFolded, type Paged, settings } from '../store'
import { hueFor, iconFor, nothingWaits } from '../ui'

interface Line {
  key: string
  /** 0 a repository, 1 something in it, 2 a repository where nothing waits. */
  kind: 0 | 1 | 2
  title: string
  detail: string
  tone: Tone
  who: string
  icon: string | null
  hue: Hue
  on: boolean
  /** How many there are, of a repository, or that there is none. */
  many: string
  open: boolean
  issue: boolean
  at: number | null
  /** Its checks, a mark each: how it went, and a 1 for the Meter that draws them. */
  ticks: Tone[]
  ones: number[]
  wide: number
  /** The same for a screen reader. */
  spoken: string
  ticked: boolean
  /** It has none, and that is known. */
  bare: boolean
}
const LINE: Omit<Line, 'key' | 'title' | 'who'> = {
  kind: 0,
  detail: '',
  tone: 'default',
  icon: null,
  hue: 'none',
  on: false,
  many: '',
  open: true,
  issue: false,
  at: null,
  ticks: [],
  ones: [],
  wide: 0,
  spoken: '',
  ticked: false,
  bare: false,
}

export const matches = (c: Card, query: string, me: Person): boolean => {
  const q = query.trim().toLowerCase()
  if (!q) return true
  const words =
    `${c.title} ${c.repo}#${c.number} ${nameOf(c.author)} ${c.author.login} ${why(c, me).text}`.toLowerCase()
  return q.split(/\s+/).every((w) => words.includes(w))
}

const made = new WeakMap<Card, { me: string; row: Line }>()
const lineOf = (c: Card, me: Person): Line => {
  const known = made.get(c)
  if (known?.me === me.login) return known.row
  const said = why(c, me)
  const pr = c.state === 'OPEN' ? c.pr : null
  const { total = 0, passed = 0, failed = 0, cancelled = 0, running = 0 } = pr?.checks ?? {}
  const ticks = ticksOf(passed, failed + cancelled, running)
  const row: Line = {
    ...LINE,
    key: keyOf(c),
    kind: 1,
    title: c.title,
    detail: said.text,
    tone: said.tone === 'muted' ? 'default' : said.tone,
    who: nameOf(c.author),
    icon: iconFor(c.author) ?? null,
    hue: hueFor(c.author),
    issue: c.kind === 'issue',
    // What the list is ordered by.
    at: c.updated,
    ticks,
    ones: ticks.map(() => 1),
    wide: ticks.length * 5 - 2,
    spoken: pr && total ? pipelineSaid(pr.checks) : '',
    ticked: total > 0,
    bare: !!pr && !total && !pr.unread.includes('checks'),
  }
  made.set(c, { me: me.login, row })
  return row
}

export interface Group {
  repo: string
  problem: Problem | null
  cards: Card[]
}

const STEPS: readonly [Step | null, string][] = [
  [null, 'All'],
  ['fix', 'Fix'],
  ['answer', 'Answer'],
  ['review', 'Review'],
  ['merge', 'Merge'],
  ['drafts', 'Drafts'],
]

/** What the person looks for in what waits: words, and a step. */
export function useSections(pending: Paged) {
  const [finding, setFinding] = createSignal(false)
  const [query, setQuery] = createSignal('')
  const [step, setStep] = createSignal<Step | null>(null)
  const me = () => pending.value()?.viewer as Person
  const found = createMemo<Group[]>(() =>
    (pending.value()?.repos ?? []).map(({ repo, problem, items }) => ({
      repo,
      problem,
      cards: items.filter((c) => matches(c, query(), me())),
    })),
  )
  const cards = createMemo(() => found().flatMap((g) => g.cards))
  return {
    finding,
    find() {
      setQuery('')
      setFinding(!finding())
    },
    query,
    setQuery,
    step,
    setStep,
    me,
    /** `Fix 1`, with a `+` while there are older ones to load; only `Fix` before anything is read. */
    label: (s: Step | null, name: string) =>
      !pending.value()
        ? name
        : `${name} ${s ? cards().filter((c) => stepOf(c, me()) === s).length : cards().length}${pending.more() ? '+' : ''}`,
    groups: createMemo(() => {
      const s = step()
      return s ? found().map((g) => ({ ...g, cards: g.cards.filter((c) => stepOf(c, me()) === s) })) : found()
    }),
    /** Only some of what waits is asked for. */
    some: () => !!query().trim() || !!step(),
  }
}
export type Looking = ReturnType<typeof useSections>

export function Find(props: { by: Looking }) {
  return (
    <Column padding={[4, 16, 12, 16]}>
      <TextField
        testTag="query"
        leadingIcon="search"
        placeholder="A title, a number, a person"
        value={props.by.query()}
        clearable
        autofocus
        imeAction="search"
        autocorrect={false}
        onChange={props.by.setQuery}
      />
    </Column>
  )
}

/** The next steps, each with how many wait for it. `children`: what else there is to pick. */
export function Steps(props: { by: Looking; off?: boolean; onPick?: () => void; children?: JSX.Element }) {
  return (
    <Scroll axis="horizontal">
      <Row testTag="steps" gap={8} padding={[4, 16, 10, 16]}>
        <For each={STEPS}>
          {([step, name]) => (
            <Chip
              testTag={`step-${step ?? 'all'}`}
              text={props.by.label(step, name)}
              selected={!props.off && props.by.step() === step}
              onPress={() => {
                props.onPick?.()
                props.by.setStep(step)
              }}
            />
          )}
        </For>
        {props.children}
      </Row>
    </Scroll>
  )
}

/** Folded or not: while somebody looks for words, what has them shows. */
export const isOpen = (repo: string, by: Looking): boolean => !!by.query().trim() || !isFolded(repo)

export function Sections(props: {
  testTag: string
  of: Paged
  by: Looking
  groups: Group[]
  /** All that is open there, not what waits. */
  every?: boolean
  /** The one beside the list. */
  on?: string
  onPress: (c: Card) => void
  header?: JSX.Element
  footer?: JSX.Element
}) {
  const rows = createList<Line>({ key: 'key', kind: 'kind' })
  createEffect(() => {
    const out: Line[] = []
    for (const { repo, problem, cards } of props.groups) {
      const place = { ...LINE, key: repo, title: repo, who: shortRepo(repo) }
      if (cards.length || (problem && !props.by.some())) {
        const open = isOpen(repo, props.by)
        out.push({
          ...place,
          many: cards.length ? String(cards.length) : '',
          open,
          detail: problem ? notRead(problem) : '',
          tone: problem ? 'warning' : 'default',
        })
        for (const c of open ? cards : []) {
          const line = lineOf(c, props.by.me())
          out.push(line.key === props.on ? { ...line, on: true } : line)
        }
      } else if (!props.every && !settings().quiet && !props.by.some()) {
        // A page after this one, or what was not read, may have some of it.
        const sure = !props.of.more() && nothingWaits(props.of).sure
        out.push({ ...place, kind: 2, many: sure ? 'nothing waits' : 'none so far' })
      }
    }
    rows.set(lastPerKey(out, 'key'))
  })
  const [pulling, setPulling] = createSignal(false)
  const card = (row: Line) => props.groups.flatMap((g) => g.cards).find((c) => keyOf(c) === row.key)
  const words = (): [title: string, detail: string] =>
    props.by.query().trim()
      ? ['Nothing with that', 'It looks in titles, numbers and people.']
      : props.every
        ? ['Nothing is open', 'In the repositories looked at.']
        : props.by.step()
          ? ['Nothing waits for that', 'All has the others.']
          : !props.of.value()?.repos.length
            ? ['No repository here', 'Choose some in the menu.']
            : settings().quiet
              ? [nothingWaits(props.of).title, 'The quiet ones are hidden: the menu brings them back.']
              : [nothingWaits(props.of).title, nothingWaits(props.of).detail]
  return (
    <List
      testTag={props.testTag}
      weight={1}
      source={rows}
      refreshing={pulling()}
      onRefresh={() => {
        setPulling(true)
        void props.of.load(true).finally(() => setPulling(false))
      }}
      header={props.header}
      templates={[
        (row) => (
          <ListRow
            title={row.title}
            subtitle={row.detail}
            subtitleTone={row.tone}
            expandable
            expanded={row.open}
            leading={<Avatar name={row.who} shape="rounded" size={28} />}
            trailing={
              <>
                <Text role="strong" text={row.many} />
                <IconButton
                  icon="arrow-right"
                  label="Open the repository"
                  size={18}
                  onPress={(r: Line) => openRepo(r.key)}
                />
              </>
            }
            onPress={(r: Line) => fold(r.key)}
          />
        ),
        (row) => (
          <ListRow
            title={row.title}
            titleLines={2}
            subtitle={row.detail}
            subtitleTone={row.tone}
            selected={row.on}
            leading={<Avatar name={row.who} hue={row.hue} icon={row.icon} size={28} />}
            trailing={
              <Column align="end" gap={6}>
                <Timestamp at={row.at} style="short" role="codeSmall" tone="muted" />
                <Meter
                  visible={row.ticked}
                  width={row.wide}
                  thickness={10}
                  values={row.ones}
                  tones={row.ticks}
                  a11yLabel={row.spoken}
                />
                <Text role="small" tone="muted" visible={row.bare} text="no checks" />
                <Icon visible={row.issue} name="circle-dot" size={14} tone="faint" />
              </Column>
            }
            onPress={(r: Line) => {
              const c = card(r)
              if (c) props.onPress(c)
            }}
            onLongPress={(r: Line) => {
              const c = card(r)
              if (c) void cardMenu(c)
            }}
          />
        ),
        (row) => (
          <ListRow
            title={row.title}
            leading={<Avatar name={row.who} shape="rounded" size={28} />}
            trailing={<Text role="small" tone="muted" text={row.many} />}
            onPress={(r: Line) => openRepo(r.key)}
          />
        ),
      ]}
      footer={props.footer}
      empty={<EmptyState testTag="empty" icon="inbox" title={words()[0]} description={words()[1]} />}
    />
  )
}
