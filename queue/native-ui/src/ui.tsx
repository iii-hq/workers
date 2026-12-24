/** The pieces the pages share. */

import {
  type Accessor,
  Button,
  Column,
  type Component,
  createSignal,
  EmptyState,
  iii,
  type JSX,
  type JsonObject,
  Row,
  Sentence,
  Sheet,
  Show,
  Spinner,
  StatusPanel,
  Switch,
  Text,
  untrack,
} from '@iii-dev/native-ui'
import { putBack, putBackAll } from './actions'
import { createOpening, Opening } from './aim'
import type { Letter, Queue } from './model/api'
import { isExpired } from './model/letters'
import { missedText, namesText, paceOf, putBackAt, unheardText } from './model/pace'
import { count, grouped, listText, plural, whenText } from './model/time'
import {
  clock,
  deadCount,
  deadKnown,
  deadOf,
  isActing,
  lettersOf,
  load,
  loadDead,
  loadError,
  now,
  OnScreen,
  onlyAll,
  overview,
  queueOf,
  readingOf,
  usePlace,
  useQueues,
} from './store'

/** A page of the app: it follows the worker, and what is in it knows when another page covers it. */
export const screen = (View: Component<{ params: JsonObject }>) => (props: { params: JsonObject }) => {
  useQueues()
  return (
    <OnScreen.Provider value={usePlace()}>
      <Opening.Provider value={createOpening()}>
        <View params={props.params} />
      </Opening.Provider>
    </OnScreen.Provider>
  )
}

export const isWide = (): boolean => iii.env.windowClass === 'wide'
/** A computer (`web` is one with Linux or Windows). A phone or a tablet may have a keyboard too, and doesn't tell. */
export const hasKeyboard = (): boolean => iii.env.platform === 'macos' || iii.env.platform === 'web'
/** The width of the pages, or a computer's where the iii app doesn't tell. */
export const pageWidth = (): number => iii.env.width || 1100
/** A panel beside a table: `most` on a computer, less where the table would be left without room (an unfolded phone). */
export const panelWidth = (most: number): number => Math.round(Math.max(320, Math.min(most, pageWidth() * 0.45)))

/** A sentence that opens a page: what matters in the ink, the rest muted. `*` begins and ends the ink. */
export function Headline(props: { text: string; small?: boolean; testTag?: string }) {
  return <Sentence testTag={props.testTag} role={props.small ? 'title' : 'display'} parts={inked(props.text)} />
}

/** What stands at each side of a page. Its body has none of it: rows go from edge to edge, the rest is in an `Inset`. */
export const SIDE = 16

export function Inset(props: { gap?: number; children?: JSX.Element }) {
  return (
    <Column gap={props.gap ?? 16} padding={[0, SIDE]}>
      {props.children}
    </Column>
  )
}

/**
 * A number a page or a widget is about. `fits` says how large it is for how many characters: it never
 * shrinks by itself, and past the last of them it is as large as a title.
 */
export function Figure(props: {
  text: string
  fits: readonly (readonly [length: number, size: number])[]
  testTag?: string
}) {
  return (
    <Text role="display" size={figureSize(props.text, props.fits)} maxLines={1} testTag={props.testTag}>
      {props.text}
    </Text>
  )
}

export const figureSize = (text: string, fits: readonly (readonly [number, number])[]): number | undefined =>
  fits.find(([length]) => text.length <= length)?.[1]

/** What lifts a smaller text at the end of a Row onto the line a figure stands on. */
export const footOf = (size: number | undefined, own: number): number =>
  Math.max(0, Math.round((size ?? 28) * 0.186) - own)

/** A small heading over a part of a page, with a few words at its end. */
export function Section(props: {
  title: string
  aside?: string | null
  testTag?: string
  /** Its children are rows, from edge to edge. */
  rows?: boolean
  children?: JSX.Element
}) {
  return (
    <Column gap={8} testTag={props.testTag}>
      <Row gap={12} align="center" padding={[0, SIDE]}>
        <Text role="micro" tone="muted" maxLines={1} testTag={props.testTag && `${props.testTag}-title`}>
          {props.title}
        </Text>
        {/* The heading stays whole: the words at the end give way. */}
        <Text
          role="small"
          tone="muted"
          maxLines={1}
          weight={1}
          align="end"
          visible={!!props.aside}
          testTag={props.testTag && `${props.testTag}-aside`}
        >
          {props.aside ?? ''}
        </Text>
      </Row>
      <Column gap={8} padding={props.rows ? 0 : [0, SIDE]}>
        {props.children}
      </Column>
    </Column>
  )
}

/** Before there is anything to show: reading, or why not. */
export function Waiting() {
  return (
    <Show when={loadError()} fallback={<Spinner testTag="loading" padding={32} />}>
      {(message: Accessor<string>) => (
        <EmptyState
          testTag="error"
          icon="layers"
          title="Couldn’t read the queues"
          description={message()}
          actions={
            <Button testTag="retry" small enabled={iii.env.online} onPress={() => void load()}>
              Retry
            </Button>
          }
        />
      )}
    </Show>
  )
}

/** Where nobody can look at what gave up for a while (`onlyAll`): the one thing that still can be done. */
export function AllBack(props: { queue: string; testTag: string; weight?: number; small?: boolean }) {
  const q = () => queueOf(props.queue)
  const total = () => {
    const queue = q()
    return queue && onlyAll(queue) ? deadCount(queue) : 0
  }
  return (
    <Show when={total() > 0}>
      <Button
        testTag={props.testTag}
        kind="primary"
        weight={props.weight}
        small={props.small}
        enabled={iii.env.online && !isActing(props.queue)}
        onPress={() => void putBackAll(props.queue, total())}
      >
        {`Put back all ${grouped(total())}`}
      </Button>
    </Show>
  )
}

/** Where none of what gave up shows: why, when that isn't because none is left (`children`). */
export function NoneRead(props: { queue: string; allBack?: boolean; children: JSX.Element }) {
  const unknown = () => {
    const q = queueOf(props.queue)
    return !!q && !deadKnown(q)
  }
  return (
    <Show
      when={deadOf(props.queue)?.error}
      fallback={
        <Show when={unknown()} fallback={props.children}>
          <EmptyState
            testTag="none-told"
            icon="inbox"
            title="Nothing to show"
            description={`${transportName()} doesn’t say what gave up in ${props.queue}.`}
          />
        </Show>
      }
    >
      {(error: Accessor<string>) => (
        <EmptyState
          testTag="none-read"
          icon="triangle-alert"
          title="Couldn’t read what gave up"
          description={error()}
          actions={
            <Row gap={8}>
              <Show when={props.allBack}>
                <AllBack queue={props.queue} testTag="back-all" small />
              </Show>
              <Button
                testTag="read-again"
                kind={props.allBack && deadOf(props.queue)?.onlyAll ? 'outline' : 'primary'}
                small
                onPress={() => void loadDead(props.queue)}
              >
                Retry
              </Button>
            </Row>
          }
        />
      )}
    </Show>
  )
}

/** Over a page that shows what it read before. */
export function Stale(props: { inset?: boolean }) {
  const said = () =>
    !overview() ? null : !iii.env.online ? 'The engine is not connected.' : loadError() ? loadError() : null
  return (
    <Show when={said()}>
      {(detail: Accessor<string>) => (
        <Column padding={props.inset ? [0, SIDE] : 0}>
          <StatusPanel testTag="notice" variant="warn" headline="This may be out of date" detail={detail()} />
        </Column>
      )}
    </Show>
  )
}

/** A page about a queue that is not there (any more). */
export function NoQueue(props: { name: string }) {
  return (
    <Show when={overview()} fallback={<Waiting />}>
      <EmptyState
        testTag="no-queue"
        icon="layers"
        title={`${props.name} is not here`}
        description={
          overview()?.can.totals
            ? 'No worker listens to it now, and nothing waits or gave up in it.'
            : `No worker listens to it now. ${transportName()} doesn’t say whether anything is left in it.`
        }
      />
    </Show>
  )
}

const TRANSPORTS: Record<string, string> = { redis: 'Redis', rabbitmq: 'RabbitMQ', builtin: 'iii' }
export const transportName = (): string => TRANSPORTS[overview()?.adapter ?? 'builtin'] ?? overview()?.adapter ?? ''

/** What this transport doesn't tell of a queue, in a sentence; null when it tells all this app shows. */
export function untold(q: Queue): string | null {
  const told = notTold(q)
  if (q.deadAt === null) return told
  const at = whenText(clock(), q.deadAt, now(), true)
  return [`What gave up was counted at ${at}: it is being gone through now.`, told].filter(Boolean).join(' ')
}

function notTold(q: Queue): string | null {
  if (q.unheard) return unheardText(q)
  if (q.left) {
    const { waiting, dead } = q.left
    const what = [
      waiting ? `${grouped(waiting)} more ${plural(waiting, 'waits', 'wait')}` : '',
      dead ? `${grouped(dead)} of what gave up ${plural(dead, 'was', 'were')}` : '',
    ]
    return `${listText(what.filter(Boolean))} for a listener that is gone: ${waiting + dead === 1 ? 'it stays' : 'they stay'} until it is back.`
  }
  if (q.waiting === null) return `${transportName()} doesn’t say how many wait here, or how many were handled.`
  if (q.delivered === null) return `${transportName()} doesn’t say how many were handled, so there is no pace to show.`
  return null
}

/** In a widget: why there is nothing to count here. */
export const NoTotals = (props: { queue: Queue }) => (
  <Column weight={1} justify="center">
    <Text testTag="widget-empty" tone="muted" align="center" maxLines={4}>
      {untold(props.queue) ?? ''}
    </Text>
  </Column>
)

// ── Putting back ────────────────────────────────────────────────────────────

export interface Ask {
  queue: string
  letters: readonly Letter[]
  /** So many more are there since these were shown. */
  came: number
}

/** What happens to the messages that go back, before they go. */
export function PutBackSheet(props: { ask: Ask | null; onClose: () => void }) {
  return <Show when={props.ask}>{(ask: Accessor<Ask>) => <PutBackForm ask={ask()} onClose={props.onClose} />}</Show>
}

function PutBackForm(props: { ask: Ask; onClose: () => void }) {
  const [leave, setLeave] = createSignal(true)
  const queue = () => queueOf(props.ask.queue)
  // As they were when it opened: what is read meanwhile changes neither the number nor which ones go.
  const reading = untrack(() => readingOf(props.ask.queue))
  const opened = untrack(now)
  const known = new Set(untrack(() => lettersOf(props.ask.queue)).map((l) => l.id))
  const old = (l: Letter) => isExpired(l, reading, opened)
  const expired = () => props.ask.letters.filter(old)
  const came = () => props.ask.came + lettersOf(props.ask.queue).filter((l) => !known.has(l.id)).length
  /** All of them expired: there is nothing to leave out. */
  const choice = () => expired().length > 0 && expired().length < props.ask.letters.length
  const going = () => (choice() && leave() ? props.ask.letters.filter((l) => !old(l)) : props.ask.letters)
  const one = () => going().length === 1
  const lines = () => {
    const q = queue()
    const said: string[] = []
    if (!q) return said
    const wait = q.waiting ?? 0
    if (q.unheard) said.push(unheardText(q))
    else if (q.waiting !== null) {
      said.push(
        wait
          ? `${one() ? 'It goes' : 'They go'} to the end of the line, behind the ${grouped(wait)} that ${wait === 1 ? 'waits' : 'wait'} now.`
          : `Nothing waits in ${q.name}: ${one() ? 'it is' : 'they are'} next.`,
      )
    }
    if (!q.unheard && missedText(q)) {
      said.push(`Nobody runs ${namesText(q.nobodyRuns)} now: ${one() ? 'it waits' : 'they wait'} until a worker does.`)
    }
    const [at, pace] = [putBackAt(q, going().length, now()), paceOf(q)]
    if (at !== null && pace && wait && pace.leave >= 1) {
      said.push(
        `${one() ? 'It' : 'The last one'} leaves at about *${whenText(clock(), at, now())}*, at the ${grouped(pace.leave)} a minute it does now.`,
      )
    }
    const tries = q.rules?.tries ?? Math.max(0, ...going().map((l) => l.attempts))
    if (tries > 0) said.push(`${one() ? 'It' : 'Each one'} gets its ${count(tries, 'try', 'tries')} again.`)
    if (came()) said.push(`${grouped(came())} more gave up meanwhile: ${came() === 1 ? 'it stays' : 'they stay'} here.`)
    return said
  }
  const send = () => {
    // Before it closes: nothing of the ask can be read after.
    const [name, letters] = [props.ask.queue, going()]
    props.onClose()
    void putBack(name, letters)
  }
  return (
    <Sheet
      testTag="put-back-sheet"
      open
      title={`Put back ${count(going().length, 'message')}`}
      onDismiss={() => props.onClose()}
    >
      {/* The host brings a sheet's sides. */}
      <Column gap={16} padding={[4, 0, 16, 0]}>
        <Column gap={8} testTag="put-back-lines">
          {lines().map((line) => (
            <Sentence role="body" parts={inked(line)} />
          ))}
        </Column>
        <Column gap={4} visible={choice()}>
          <Switch
            testTag="leave-expired"
            checked={leave()}
            label={`Leave out ${expired().length} that expired`}
            onChange={setLeave}
          />
          <Text role="small" tone="muted">
            {`Their ${reading.expires} is past.`}
          </Text>
        </Column>
        <Row gap={8}>
          <Button testTag="put-back-cancel" kind="outline" onPress={() => props.onClose()}>
            Cancel
          </Button>
          <Button
            testTag="put-back-go"
            kind="primary"
            weight={1}
            enabled={iii.env.online && going().length > 0}
            onPress={send}
          >
            {`Put back ${grouped(going().length)}`}
          </Button>
        </Row>
      </Column>
    </Sheet>
  )
}

/** The parts of a Sentence from words with `*` around the ones in the ink. */
export const inked = (text: string): (string | { id: string; text: string })[] =>
  text
    .split('*')
    .map((t, i) => (i % 2 ? { id: String(i), text: t.trim() } : t.trim()))
    .filter((part) => (typeof part === 'string' ? part : part.text))

/** A few words that stay on one line, with spaces that do not break. */
export const whole = (text: string): string => (text.length <= 20 ? text.replace(/ /g, '\u00a0') : text)
