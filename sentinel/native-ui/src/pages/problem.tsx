/**
 * One problem (N13): what is known of it, when it comes, why, and what to do
 * about it. While an agent looks (N14) it says how far it is; when the agent
 * could not tell (N15), what it checked. The page, and the middle of a wide
 * window, are the same view.
 */

import {
  type Accessor,
  Badge,
  Button,
  Card,
  CodeView,
  Column,
  createEffect,
  createMemo,
  createSignal,
  EmptyState,
  For,
  HeatGrid,
  Icon,
  iii,
  ListRow,
  Row,
  Show,
  Spinner,
  type StepItem,
  Steps,
  Text,
  Timeline,
} from '@iii-dev/native-ui'
import { close, findOut, hearAgain, openAgain, openLink, openProblem, stopLooking, undo } from '../actions'
import {
  type Activity,
  type Cause,
  type Details,
  type Evidence,
  type Hours,
  type Move,
  type Occurrence,
  readActivity,
  readDetails,
  readMoves,
  readOccurrences,
} from '../model/api'
import { clip } from '../model/error'
import { dailyOf, daysBack, habitOf, heatOf, hoursOf } from '../model/hours'
import {
  gaveNothing,
  isLooking,
  isOpen,
  knownFrom,
  type Card as ProblemCard,
  silence as silenceOf,
} from '../model/problems'
import { clockTime, count, DAY, daysAway, midnight, tookText } from '../model/time'
import { dayName, firstSentence, moveText, problemHero, ruleSaid, SURE, sinceText, UNREAD, upper } from '../model/words'
import {
  BEGINNING,
  card,
  cardFor,
  clock,
  day,
  done,
  FN,
  hueOf,
  isActing,
  looks,
  now,
  reading,
  sameClock,
  useOf,
  view,
  watch,
} from '../store'
import { Long, Many, Section, Waiting } from '../ui'
import { Look, SinceItBegan } from './look'
import { FixSheet, LookAgainSheet, SolvedSheet } from './sheets'
import { ProblemRow } from './today'

/** Everything one view of a problem reads. */
export interface Subject {
  id: Accessor<string>
  card: Accessor<ProblemCard | null>
  details: Accessor<Details | null>
  /** 30 days, with the moment of each error. */
  hours: Accessor<Hours>
  /** From when on none in them means that there was none. */
  known: Accessor<number>
  errors: Accessor<readonly Occurrence[] | null>
  /** The latest moves, and how many there were in all. */
  moves: Accessor<{ moves: readonly Move[]; total: number }>
  /** The look that ran while this view was open, once it ended: how it did is news. */
  news: Accessor<ProblemCard['look'] | null>
  error: Accessor<string>
  gone: Accessor<boolean>
  reload: () => void
  /** The message that asks for its fix is open: asked for by the buttons, or by the one already sent. */
  fixing: Accessor<boolean>
  setFixing: (open: boolean) => void
  /** Goes to another problem, where the page is not the way: on a desk it is picked. */
  open?: (id: string) => void
  /** Before anything done to it, or that leads away from it: then it is the one picked. */
  hold: () => void
}

/** The errors read with a problem: enough for its bars and the last ones. */
const ERRORS = 50

export function useSubject(id: Accessor<string>, open?: (id: string) => void): Subject {
  const of = () => (id() ? { group_id: id() } : null)
  const details = useOf(id, FN.get, of, readDetails)
  const month = createMemo(() => {
    // Asked from a midnight, so that it is one question a day.
    const from = daysBack(clock(), now(), 29)
    return id() && reading()
      ? { group_ids: [id()], from_ms: from, times: true, viewer_timezone: iii.env.timeZone }
      : null
  })
  const activity = useOf<Activity>(id, FN.activity, month, readActivity)
  const errors = useOf(
    id,
    FN.errors,
    () => (id() ? { group_id: id(), limit: ERRORS, message_max_chars: BEGINNING } : null),
    readOccurrences,
  )
  const history = useOf(id, FN.history, () => (id() ? { group_id: id(), limit: 30 } : null), readMoves)
  // One that the list left out, closed long ago or past the 200: from its own reading.
  const it = createMemo(() => {
    const read = details.value()
    const c = card(id()) ?? (read ? cardFor(read.problem) : null)
    if (!c || c.look || !read) return c
    // The list of looks may be cut: its own reading knows the last one, or that there was none.
    return { ...c, look: read.look ?? undefined, unlooked: !read.look && !read.cause }
  })
  const [seen, setSeen] = createSignal<string | null>(null)
  const [fixing, setFixing] = createSignal(false)
  createEffect(() => {
    const look = it()?.look
    if (look?.status === 'running') setSeen(look.id)
  })
  return {
    id,
    card: it,
    news: () => {
      const look = it()?.look
      return look && look.id === seen() && look.status !== 'running' ? look : null
    },
    details: details.value,
    hours: () => hoursOf(activity.value() ?? day(), id()),
    known: () => knownFrom(it()?.watch ?? watch(), activity.value() ?? day()),
    errors: () => errors.value()?.errors ?? null,
    moves: () => history.value() ?? { moves: [], total: 0 },
    error: details.error,
    gone: details.gone,
    reload: details.reload,
    fixing,
    setFixing,
    open,
    hold: () => {
      if (id()) open?.(id())
    },
  }
}

/** The others with the same cause that are still open: those this one names, or that name it. */
export function useSame(subject: Subject) {
  const named = () =>
    (subject.details()?.cause?.related ?? subject.card()?.problem.brief?.related ?? [])
      .map((id) => card(id))
      .filter((c): c is ProblemCard => !!c && c.problem.id !== subject.id())
  /** The one whose cause explains this one. */
  const head = () => view().with.find((w) => w.rows.some((c) => c.problem.id === subject.id()))?.head ?? null
  return { named, head, open: () => named().filter((c) => isOpen(c.problem)) }
}

export function Missing(props: { subject: Subject }) {
  return (
    <Show
      when={props.subject.gone()}
      fallback={<Waiting what="the problem" error={props.subject.error()} retry={props.subject.reload} />}
    >
      <EmptyState
        testTag="gone"
        icon="radar"
        title="This problem is not kept any more"
        description="Closed ones are archived after a while."
      />
    </Show>
  )
}

/** The parts of a problem, in the order a person asks them. */
export function Body(props: {
  subject: Subject
  /** Its errors, its past and what it stands on are beside it. */
  beside?: boolean
  /** What it says first is over it too: this is the middle of a desk. */
  bare?: boolean
  onPick?: (i: number) => void
}) {
  const c = () => props.subject.card() as ProblemCard
  const cause = () => props.subject.details()?.cause ?? null
  const said = () => hero(c(), props.subject.news())
  const same = useSame(props.subject)
  return (
    <>
      <Show
        when={isLooking(c())}
        fallback={
          <Column gap={4} padding={[0, 16]} testTag="problem-hero" visible={!props.bare}>
            <Text role="display">{said().title}</Text>
            <Text tone="secondary">{said().line}</Text>
          </Column>
        }
      >
        <Look subject={props.subject} />
      </Show>
      <Show when={props.subject.details()?.sameAs}>
        {(other: Accessor<string>) => (
          <Section testTag="same-as" title="THE SAME AS ANOTHER ONE">
            <Text tone="secondary">
              Only a secret told the two apart, and it is gone. New errors count in the other one.
            </Text>
            <Button
              testTag="go-same-as"
              kind="outline"
              small
              onPress={() => (props.subject.open ?? openProblem)(other())}
            >
              Open the other one
            </Button>
          </Section>
        )}
      </Show>
      <Show when={same.head()}>
        {(head: Accessor<ProblemCard>) => (
          <Section testTag="head" title="CAME WITH ANOTHER ONE" aside="the agent says so" rows>
            <ProblemRow
              card={head()}
              line="Its cause explains this one too"
              testTag="go-head"
              onPress={props.subject.open && (() => props.subject.open?.(head().problem.id))}
            />
          </Section>
        )}
      </Show>
      <Show
        when={isLooking(c()) || (c().going && !cause())}
        fallback={<When subject={props.subject} broad={props.bare || props.beside} />}
      >
        <SinceItBegan subject={props.subject} />
      </Show>
      <Show when={cause()}>
        {(it: Accessor<Cause>) => (
          <>
            <Why cause={it()} found={c().found} onPick={props.onPick} />
            <WhatToDo cause={it()} subject={props.subject} />
          </>
        )}
      </Show>
      <Show when={same.named().length}>
        <Section testTag="same" title="SAME CAUSE" aside="the agent says so" rows>
          <Column>
            <Many of={same.named()} id={(o) => o.problem.id} testTag="same">
              {(o) => (
                <ProblemRow
                  card={o()}
                  line={sameLine(o())}
                  onPress={props.subject.open && (() => props.subject.open?.(o().problem.id))}
                />
              )}
            </Many>
          </Column>
        </Section>
      </Show>
      <Show when={!props.bare && !props.beside}>
        <LastErrors subject={props.subject} />
        <History subject={props.subject} />
      </Show>
    </>
  )
}

const sameLine = (c: ProblemCard) =>
  `${c.problem.worker}${isOpen(c.problem) ? '' : c.problem.status === 'ignored' ? ' · silenced' : ' · closed'}`

/** The first words: what became of the look they waited for, else how the problem stands. */
export function hero(c: ProblemCard, news: ProblemCard['look'] | null): { title: string; line: string } {
  const usual = problemHero(c, clock(), now())
  if (!isOpen(c.problem)) return usual
  const going = c.going
    ? `And it is still going: ${count(c.stretch.count, 'error')} since ${sinceText(clock(), c.stretch.since, now())}.`
    : usual.line
  const took = tookText(news?.tookMs ?? 0)
  if (news?.status === 'cancelled') {
    const at = Math.round((news.tookMs ?? 0) / 1000)
    return {
      title: `You stopped it at ${Math.floor(at / 60)}:${String(at % 60).padStart(2, '0')}`,
      line: `${c.problem.brief ? 'What was known before stays here.' : 'Nothing was written down.'}${c.going ? ' The errors go on.' : ''}`,
    }
  }
  if (news?.status === 'failed') {
    return { title: `It broke off after ${took}`, line: news.error ?? 'The agent did not say why.' }
  }
  if (news && c.found) return { title: `Found it, in ${took}`, line: going }
  if (!c.found && !c.back && gaveNothing(c)) {
    const look = c.look
    const when = look ? lately(look.startedAt) : null
    return {
      title: 'No cause found yet',
      line: look?.tookMs ? `An agent looked for ${tookText(look.tookMs)}${when ? ` ${when}` : ''}.` : usual.line,
    }
  }
  return usual
}

/** `this morning`, `yesterday`, `on Monday`. */
function lately(at: number): string {
  const days = daysAway(clock(), at, now())
  if (days === 0)
    return at < midnight(clock(), now()) + DAY / 2 && now() >= midnight(clock(), now()) + DAY / 2
      ? 'this morning'
      : 'today'
  if (days === -1) return 'yesterday'
  return `on ${dayName(clock(), at, now())}`
}

// ── When ────────────────────────────────────────────────────────────────────

export function When(props: { subject: Subject; broad?: boolean }) {
  const c = () => props.subject.card() as ProblemCard
  const h = props.subject.hours
  const daily = () => dailyOf(h(), clock(), now())
  return (
    <Show when={h().hours.length}>
      <Show
        when={gaveNothing(c()) && !c().back && daily()}
        fallback={<ByHour subject={props.subject} broad={props.broad} />}
      >
        {(often: Accessor<string>) => <ByDay subject={props.subject} often={often()} />}
      </Show>
    </Show>
  )
}

/** The days it came on, by hour. */
function ByHour(props: { subject: Subject; broad?: boolean }) {
  const c = () => props.subject.card() as ProblemCard
  const [picked, setPicked] = createSignal<[number, number] | null>(null)
  const heat = createMemo(() =>
    heatOf(
      props.subject.hours(),
      clock(),
      now(),
      {
        going: c().going,
        stopped: c().stopped && isOpen(c().problem),
        first: c().problem.first,
        from: props.subject.known(),
      },
      props.broad ? 10 : undefined,
    ),
  )
  createEffect(() => {
    props.subject.id()
    setPicked(null)
  })
  const at = () => picked() ?? heat()?.latest ?? [0, 0]
  const said = () => heat()?.tell(at()[0], at()[1])
  return (
    <Section
      testTag="when"
      title="WHEN"
      aside={`${count(c().problem.count, 'error')}${daysAway(clock(), c().problem.first, now()) === 0 ? ', all today' : ` since ${dayName(clock(), c().problem.first, now())}`}`}
    >
      <HeatGrid
        testTag="heat"
        rows={heat()?.rows ?? []}
        columns={heat()?.columns ?? []}
        cells={heat()?.cells ?? []}
        selected={at()}
        hue={hueOf(c().problem.worker)}
        onSelect={(r: number, col: number) => setPicked([r, col])}
      />
      <Card testTag="cell" gap={4}>
        <Row gap={12}>
          <Text role="code" weight={1}>
            {said()?.title ?? ''}
          </Text>
          <Text>{said()?.errors ?? ''}</Text>
        </Row>
        <Text role="small" tone="secondary">
          {said()?.text ?? ''}
        </Text>
      </Card>
    </Section>
  )
}

/** One that comes a little every day: the last seven, side by side. */
function ByDay(props: { subject: Subject; often: string }) {
  const c = () => props.subject.card() as ProblemCard
  const from = () => midnight(clock(), now(), -6)
  const times = () =>
    (props.subject.hours().times ?? props.subject.hours().hours.map((x) => x.at)).filter((t) => t >= from())
  const first = () => {
    const p = c().problem
    return `The first was on ${dayName(clock(), p.first, now())}${p.firstVersion ? `, on ${p.worker} ${p.firstVersion}` : ''}.`
  }
  return (
    <Section testTag="when" title="LAST 7 DAYS" aside={`${count(times().length, 'error')}, ${props.often}`}>
      <Timeline
        testTag="days"
        from={from()}
        to={midnight(clock(), now(), 1)}
        now={sameClock()}
        zone={clock().timezone}
        labelWidth={0}
        tracks={[
          {
            id: 'it',
            label: c().problem.worker,
            hue: hueOf(c().problem.worker),
            marks: times()
              .slice(-200)
              .map((at) => ({ at })),
          },
        ]}
      />
      <Text role="small" tone="secondary">
        {[first(), habitOf(props.subject.hours(), clock())].filter(Boolean).join(' ')}
      </Text>
    </Section>
  )
}

// ── Why ─────────────────────────────────────────────────────────────────────

const NAMES = { trace: 'in its trace', log: 'in its log' } as const
const fromText = (e: Evidence): string =>
  e.kind === 'code' ? `${e.path ?? 'the code'}${e.line === null ? '' : `, line ${e.line}`}` : NAMES[e.kind]

const LANGUAGES: Record<string, string> = {
  rs: 'rust',
  ts: 'ts',
  tsx: 'tsx',
  js: 'js',
  py: 'python',
  go: 'go',
  swift: 'swift',
  kt: 'kotlin',
  sql: 'sql',
  yaml: 'yaml',
  yml: 'yaml',
  toml: 'toml',
  json: 'json',
  sh: 'sh',
}
const languageOf = (path: string | null) => LANGUAGES[path?.split('.').pop() ?? ''] ?? null

/** One thing a cause stands on, or one that nobody could read. */
export interface Piece {
  title: string
  from: string
  evidence: Evidence | null
  text: string
  /** The words after the title. */
  rest: string
}

/** A title and the words after it: `It asks for every item at once`, `Nothing asks a second time.` */
function headed(text: string): { title: string; rest: string } {
  const flat = text.replace(/\s+/g, ' ').trim()
  const first = firstSentence(flat, 90)
  if (first.endsWith('…')) return { title: first, rest: flat }
  return { title: first.replace(/\.$/, ''), rest: flat.slice(first.length).trim() }
}

export const piecesOf = (cause: Cause): Piece[] => [
  ...cause.evidence.map((e) => ({ ...headed(e.why || e.excerpt), from: fromText(e), evidence: e, text: e.why })),
  ...cause.missing.map((m) => {
    // `How big the file was: backup doesn't write it in its log`: what is missing, and why.
    const [, what, reason] = /^([^.]{3,60}?): (.+)$/s.exec(m) ?? []
    if (what) return { title: what, rest: '', from: `Missing: ${reason}`, evidence: null, text: m }
    return { ...headed(m), from: 'missing', evidence: null, text: m }
  }),
]

/** What a piece says, in full: the code or the log, and what it proves. */
export function PieceCard(props: { piece: Piece; selected?: boolean; titled?: boolean; testTag?: string }) {
  const e = () => props.piece.evidence
  /** The title is the first sentence of the words: said once. */
  const words = () => (props.titled ? props.piece.rest : props.piece.text)
  return (
    <Card testTag={props.testTag ?? 'piece'} gap={8} selected={props.selected}>
      <Text role="strong" visible={!!props.titled}>
        {props.piece.title}
      </Text>
      <Text role="codeSmall" tone="muted">
        {props.piece.from}
      </Text>
      <Show when={e()?.excerpt}>
        <Long text={e()?.excerpt ?? ''} testTag="excerpt">
          {(text) => (
            <CodeView
              testTag="excerpt"
              text={text()}
              language={e()?.kind === 'code' ? languageOf(e()?.path ?? null) : null}
              lineNumbers={e()?.kind === 'code' && e()?.line !== null}
              startLine={e()?.line ?? 1}
              selectable
            />
          )}
        </Long>
      </Show>
      <Long text={words()} testTag="words">
        {(text) => (
          <Text role="small" tone="secondary" visible={!!words()}>
            {text()}
          </Text>
        )}
      </Long>
    </Card>
  )
}

/** Pieces drawn at once: an agent writes a handful, and nothing stops it at that. */
export const PIECES = 20

/**
 * The cause, and each piece it stands on; what nobody could read stays
 * hollow. The piece picked is under them, or where `onPick` shows it.
 */
export function Why(props: { cause: Cause; found: boolean; onPick?: (i: number) => void }) {
  const [picked, setPicked] = createSignal(0)
  createEffect(() => {
    props.cause.investigationId
    props.cause.at
    // With no cause there is nothing one of them proves: they are read as a list.
    setPicked(props.found ? 0 : -1)
  })
  const pieces = createMemo(() => piecesOf(props.cause))
  const [drawn, setDrawn] = createSignal(PIECES)
  const items = () =>
    pieces().map((p): StepItem => ({ title: p.title, detail: p.from, state: p.evidence ? 'done' : 'pending' }))
  return (
    <Section
      testTag="why"
      title={props.found ? 'WHY' : 'WHAT IT CHECKED'}
      end={<Badge testTag="sure" text={SURE[props.cause.confidence]} />}
    >
      <Long text={props.cause.summary} testTag="summary">
        {(text) => (
          <Text role={props.found ? 'large' : 'body'} selectable testTag="summary">
            {text()}
          </Text>
        )}
      </Long>
      <Long text={props.cause.text === props.cause.summary ? '' : props.cause.text} testTag="because">
        {(text) => (
          <Text testTag="because" tone="secondary" selectable visible={!!text()}>
            {text()}
          </Text>
        )}
      </Long>
      <Show when={pieces().length}>
        <Steps
          testTag="proof"
          items={items().slice(0, drawn())}
          onSelect={(i: number) => (props.onPick ? props.onPick(i) : setPicked(i))}
        />
        <Show when={pieces().length > drawn()}>
          <Button testTag="proof-more" kind="outline" small onPress={() => setDrawn(drawn() + PIECES)}>
            {`Show ${Math.min(PIECES, pieces().length - drawn())} more of ${pieces().length - drawn()}`}
          </Button>
        </Show>
        <Show when={!props.onPick && pieces()[picked()]}>
          {(piece: Accessor<Piece>) => <PieceCard piece={piece()} />}
        </Show>
      </Show>
    </Section>
  )
}

// ── What to do ──────────────────────────────────────────────────────────────

const RISK = { low: 'small risk', medium: 'some risk', high: 'high risk' } as const

function WhatToDo(props: { cause: Cause; subject: Subject }) {
  const c = () => props.subject.card() as ProblemCard
  const fix = () => props.cause.fix
  const aside = () => {
    const f = fix()
    if (!f) return null
    return f.files.length ? `${RISK[f.risk]}, ${count(f.files.length, 'file')}` : RISK[f.risk]
  }
  return (
    <Show when={fix() || c().problem.link}>
      <Section testTag="what-to-do" title="WHAT TO DO" aside={aside()}>
        <Card gap={8}>
          <Show when={fix()}>
            <Long text={fix()?.text ?? ''} testTag="fix-says">
              {(text) => (
                <Text testTag="fix-says" role="strong" selectable>
                  {text()}
                </Text>
              )}
            </Long>
            <Many
              of={(fix()?.steps ?? []).map((text, i) => ({ text, n: String(i + 1) }))}
              id={(s) => s.n}
              testTag="steps"
            >
              {(step) => (
                <Row gap={8} align="start">
                  <Text role="code" tone="muted" width={20} visible={(fix()?.steps.length ?? 0) > 1}>
                    {step().n}
                  </Text>
                  <Text weight={1} tone="secondary" selectable>
                    {clip(step().text, 1000)}
                  </Text>
                </Row>
              )}
            </Many>
            <Text role="codeSmall" tone="muted" visible={!!fix()?.files.length} maxLines={6}>
              {clip(fix()?.files.join(', ') ?? '', 1000)}
            </Text>
          </Show>
          <Show when={c().problem.link}>
            {(link: Accessor<{ url: string; title: string }>) => (
              <ListRow
                testTag="link"
                icon="git-pull-request"
                title={link().title}
                subtitle={link().url}
                subtitleMono
                trailing={<Icon name="external-link" size={16} tone="muted" />}
                onPress={() => {
                  props.subject.hold()
                  openLink(link().url)
                }}
              />
            )}
          </Show>
          <Show when={c().taken && !c().problem.link && isOpen(c().problem)}>
            <Row gap={8} align="center" testTag="sent">
              <Icon name="circle-check" size={18} />
              <Text weight={1}>It is in a new chat</Text>
              <Button
                testTag="send-again"
                kind="outline"
                small
                onPress={() => {
                  props.subject.hold()
                  props.subject.setFixing(true)
                }}
              >
                Send again
              </Button>
            </Row>
          </Show>
        </Card>
      </Section>
    </Show>
  )
}

const repositoryOf = (id: string): string | null =>
  looks().find((l) => l.problemId === id && l.repository)?.repository ?? null

// ── Its errors and its past ─────────────────────────────────────────────────

export function LastErrors(props: { subject: Subject; many?: number }) {
  const c = () => props.subject.card() as ProblemCard
  const rows = () => (props.subject.errors() ?? []).slice(0, props.many ?? 3)
  const aside = () => (c().today ? `${c().today} today` : count(c().problem.count, 'error'))
  return (
    <Section testTag="errors" title="LAST ERRORS" aside={aside()} rows>
      <Show when={props.subject.errors()} fallback={<Spinner />}>
        <Column>
          <For each={rows()}>
            {(e) => (
              <ListRow
                testTag={`error:${e.id}`}
                time={e.at}
                timeTone="muted"
                zone={clock().timezone}
                title={e.message}
                subtitle={[
                  daysAway(clock(), e.at, now()) === 0 ? null : dayName(clock(), e.at, now()),
                  e.whole ? 'Everything about it is kept' : 'Only what it said is kept',
                ]
                  .filter(Boolean)
                  .join(' · ')}
                chevron
                onPress={() => void iii.nav.push('error', { id: c().problem.id, error: e.id })}
              />
            )}
          </For>
        </Column>
      </Show>
    </Section>
  )
}

/** Moves shown; what came before them is summed by the first error. */
const PAST = 10

export function usePast(subject: Subject): Accessor<{ steps: StepItem[]; whole: boolean }> {
  const when = (at: number) => {
    const day = dayName(clock(), at, now())
    return `${upper(day)}, ${clockTime(clock(), at).slice(0, 5)}`
  }
  return createMemo(() => {
    const c = subject.card()
    if (!c) return { steps: [], whole: true }
    const p = c.problem
    const { moves: read, total } = subject.moves()
    // A look that ended says how: that it began adds nothing. Nor does that it was new, under its first error.
    const moves = read.filter((m) => m.reason !== 'investigating' && m.from !== null)
    const closed = moves.find((m) => m.reason === 'resolved')
    const told = moves.find((m) => m.reason === 'diagnosed')
    const whole = moves.length <= PAST && total <= read.length
    const steps = [
      ...moves.slice(0, PAST).map((m): StepItem => {
        const said =
          m === told && !c.found
            ? 'An agent looked, and could not tell why'
            : `${moveText(m)}${m === closed && p.closedOn ? `, on ${p.closedOn}` : ''}`
        return { title: said, detail: when(m.at), state: 'done' }
      }),
      ...(whole
        ? []
        : [{ title: 'More happened before that', detail: `These are the last ${PAST}`, state: 'done' as const }]),
      {
        title: `First error${p.firstVersion ? `, on ${p.firstVersion}` : ''}`,
        detail: when(p.first),
        state: 'done' as const,
      },
    ]
    return { steps, whole }
  })
}

export function History(props: { subject: Subject }) {
  const past = usePast(props.subject)
  return (
    <Section testTag="history" title="HISTORY">
      <Steps testTag="past" items={past().steps} />
    </Section>
  )
}

// ── The buttons ─────────────────────────────────────────────────────────────

type Act = 'stop' | 'find' | 'again' | 'fix' | 'solved' | 'until' | 'silence' | 'cause'

/** What can be done now, the one to do first in front; while an agent looks, only stop it. */
function actsOf(c: ProblemCard, cause: { fix: unknown } | null, head: ProblemCard | null): Act[] {
  if (isLooking(c)) return ['stop']
  // Its cause is the other's: that is where the fix is.
  if (head && !cause) return ['cause', 'solved', 'silence']
  if (!cause) return [gaveNothing(c) ? 'again' : 'find', 'silence', 'solved']
  if (c.taken) return c.problem.version ? ['until', 'solved', 'silence'] : ['solved', 'silence']
  // What it proposes with no cause found is how to find one, not a fix to send first.
  if (!c.found) return cause.fix ? ['silence', 'again', 'fix', 'solved'] : ['silence', 'again', 'solved']
  return cause.fix ? ['fix', 'solved', 'silence'] : ['solved', 'silence', 'again']
}

/**
 * The buttons of a problem: two in the bar of a phone, the first one at its
 * end under the thumb; a row of them on a desk, the first one first.
 */
export function Actions(props: {
  subject: Subject
  onSilence: () => void
  inline?: boolean
  /** False just after another problem took the place of the one shown. */
  steady?: boolean
  /** Where to read it whole. With a cause to read, that is the first thing to do. */
  see?: { text: string; first: boolean; run: () => void }
}) {
  const c = () => props.subject.card() as ProblemCard
  const p = () => c().problem
  const cause = () => props.subject.details()?.cause ?? null
  /** What is known of its cause before that is read: with one found, nobody is asked to find it out. */
  const known = () => {
    const brief = p().brief
    return cause() ?? (brief && !props.subject.details() ? { fix: brief.hasFix || null } : null)
  }
  const same = useSame(props.subject)
  const [solving, setSolving] = createSignal(false)
  const [asking, setAsking] = createSignal(false)
  const busy = () => isActing(p().id)
  const errors = () => props.subject.errors() ?? []
  /** The first one ever, when it is among those read. */
  const oldest = () => (errors().length >= ERRORS ? null : (errors()[errors().length - 1] ?? null))
  /** Those with the same cause, and of them how many would be closed with it: one that still fails is not. */
  const others = () => same.open().map((o) => o.problem)
  const can = () => iii.env.online && !busy() && props.steady !== false
  const held = (run: () => void) => () => {
    props.subject.hold()
    run()
  }
  const one: Record<Act, () => { tag: string; text: string; icon?: string; enabled?: boolean; run: () => void }> = {
    stop: () => ({
      tag: 'stop',
      text: 'Stop',
      icon: 'circle-stop',
      enabled: c().look?.status === 'running',
      run: () => {
        const look = c().look
        if (look) void stopLooking(look)
      },
    }),
    find: () => ({ tag: 'find-out', text: 'Find out why', run: () => void findOut(p()) }),
    again: () => ({ tag: 'look-again', text: 'Look again', run: () => setAsking(true) }),
    fix: () => ({
      tag: 'fix',
      text: 'Fix it',
      icon: 'wrench',
      enabled: !!cause(),
      run: () => props.subject.setFixing(true),
    }),
    solved: () => ({ tag: 'solved', text: 'Solved', run: () => setSolving(true) }),
    until: () => ({
      tag: 'until',
      text: 'Close it until the fix runs',
      run: () => void close(p(), true, others()),
    }),
    silence: () => ({
      tag: 'silence',
      text: props.inline ? 'Silence' : 'Silence it',
      icon: 'bell',
      run: props.onSilence,
    }),
    cause: () => ({
      tag: 'see-cause',
      text: 'See the cause',
      run: () => {
        const head = same.head()
        if (head) (props.subject.open ?? openProblem)(head.problem.id)
      },
    }),
  }
  const all = createMemo(() => actsOf(c(), known(), same.head()))
  const first = () => all()[0]
  const acts = createMemo(() => {
    if (props.see?.first) return all().filter((a) => a !== 'fix')
    // Beside the lanes there is room for two and the way to its page, which has them all.
    if (props.see) return all().slice(0, 2)
    if (props.inline) return all()
    // The one that shuts it for good asks for room of its own: alone, or before the first.
    return first() === 'until' ? ['until' as const] : all().slice(0, 2).reverse()
  })
  const closed = () => p().status === 'ignored' || p().status === 'resolved'
  // One child of whatever holds it: a sheet that is shut takes no room between others.
  return (
    <Column>
      <Row gap={8} padding={props.inline ? 0 : [10, 16]} testTag="actions" wrap={props.inline}>
        <Show when={props.see?.first}>
          <Button testTag="open" kind="primary" small onPress={held(() => props.see?.run())}>
            {props.see?.text ?? ''}
          </Button>
        </Show>
        <Show when={!closed()} fallback={<Closed card={c()} small={props.inline} steady={props.steady} held={held} />}>
          <For each={acts()}>
            {(act) => (
              <Button
                testTag={one[act]().tag}
                kind={act === first() && act !== 'stop' && !props.see?.first ? 'primary' : 'outline'}
                icon={act === first() ? one[act]().icon : undefined}
                weight={props.inline ? undefined : act === first() ? 1.4 : 1}
                small={props.inline}
                loading={busy() && (act === 'stop' || act === 'find' || act === 'until')}
                enabled={can() && one[act]().enabled !== false}
                onPress={held(() => one[act]().run())}
              >
                {one[act]().text}
              </Button>
            )}
          </For>
        </Show>
        <Show when={props.see && !props.see.first}>
          <Button testTag="open" kind="outline" small onPress={held(() => props.see?.run())}>
            {props.see?.text ?? ''}
          </Button>
        </Show>
      </Row>
      <SolvedSheet
        open={solving()}
        problem={p()}
        ignored={c().ignored}
        others={others()}
        coming={c().taken}
        onClose={() => setSolving(false)}
      />
      <FixSheet
        open={props.subject.fixing()}
        problem={p()}
        cause={cause()}
        repository={repositoryOf(p().id)}
        onClose={() => props.subject.setFixing(false)}
      />
      <LookAgainSheet
        open={asking()}
        problem={p()}
        last={errors()[0] ?? props.subject.details()?.latest ?? null}
        first={oldest()}
        look={c().look}
        onClose={() => setAsking(false)}
      />
    </Column>
  )
}

/** One that is closed or silenced: until when, and the way back. */
function Closed(props: {
  card: ProblemCard
  small?: boolean
  steady?: boolean
  held: (run: () => void) => () => void
}) {
  const p = () => props.card.problem
  const here = () => done().find((d) => d.id === p().id)
  const silent = () => p().status === 'ignored'
  const said = () => {
    const rule = p().rule
    if (silent()) return rule ? ruleSaid(rule, p().worker) : 'Silenced'
    return p().untilVersion ? 'Closed until a new version' : 'Closed'
  }
  const line = () => {
    if (props.card.ignored) return upper(UNREAD)
    const s = silenceOf(p())
    return s
      ? `${s.done} of ${s.of} since then`
      : silent()
        ? 'It is still counted'
        : 'It opens by itself if it comes back'
  }
  const back = () => {
    const d = here()
    void (d ? undo(d.ids) : silent() ? hearAgain(p()) : openAgain(p()))
  }
  return (
    <Row gap={12} weight={1} align="center" testTag="closed-bar">
      <Column weight={1}>
        <Text role="strong" maxLines={1}>
          {said()}
        </Text>
        <Text role="small" tone="muted" maxLines={2}>
          {line()}
        </Text>
      </Column>
      <Show when={silent()}>
        <Button
          testTag="change"
          kind="outline"
          small={props.small}
          onPress={props.held(() => void iii.nav.push('silence', { id: p().id }))}
        >
          Change
        </Button>
      </Show>
      <Button
        testTag="back"
        kind="outline"
        small={props.small}
        loading={isActing(p().id)}
        enabled={iii.env.online && props.steady !== false}
        onPress={props.held(back)}
      >
        {here() ? 'Undo' : silent() ? 'Hear it again' : 'Open it again'}
      </Button>
    </Row>
  )
}
