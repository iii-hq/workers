/** The pieces the pages share. */

import {
  type Accessor,
  Button,
  Chip,
  Column,
  type Component,
  createEffect,
  createMemo,
  createSignal,
  For,
  type Hue,
  Icon,
  type IconName,
  iii,
  type JSX,
  type JsonObject,
  ListRow,
  onCleanup,
  Row,
  type RowProps,
  Scroll,
  type ScrollProps,
  Segmented,
  Show,
  StatusDot,
  StatusPanel,
  Text,
  type TimeStyle,
  Timestamp,
  type Tone,
} from '@iii-dev/native-ui'
import { lookFor } from '../actions'
import { resume, signedIn } from '../change'
import type { Env, Level, Project } from '../model/api'
import { beganAt, type Fresh, liveOf, type State, WORD } from '../model/day'
import { whenHeard } from '../model/heard'
import { isFar } from '../model/logs'
import { markOf, sameList } from '../model/same'
import { short, why } from '../model/words'
import { again, now, OnScreen, toast, useNews, usePlace, useWho, type World } from '../store'
import { high, inHand } from './field'
import { Keeps, useKeeps } from './kept'
import { Unread } from './until'

/** A page of the app: it hears the worker's news, and what is in it knows when another page covers it. */
export const screen = (View: Component<{ params: JsonObject }>) => (props: { params: JsonObject }) => (
  <OnScreen.Provider value={usePlace()}>
    <Keeps.Provider value={useKeeps()}>
      <Heard>
        <View params={props.params} />
      </Heard>
    </Keeps.Provider>
  </OnScreen.Provider>
)
function Heard(props: { children: JSX.Element }) {
  useNews()
  const who = useWho()
  createEffect(() => {
    const is = who()
    if (is) signedIn(is)
  })
  resume(lookFor)
  return <>{props.children}</>
}

/** The tone of a level of the log. */
export const TONE: Record<Level, Tone> = { debug: 'faint', info: 'muted', warn: 'warning', error: 'danger' }

/** Lower than this, whatever stands still leaves no room for what is read. */
const LOW = 500
/** A phone on its side, or a window as low as one: only the bar stands still. */
export const low = (): boolean => high() > 0 && high() < LOW
/** About how wide a column is that has `of` of the page, less its edges and what stands beside it. */
export const about = (less: number, of = 1): number => Math.max(200, (iii.env.width || 390) * of - less)

/** Three layouts: a phone, however it is held; a fold or a tablet held upright; a desk. */
export type Room = 'phone' | 'fold' | 'desk'
export function room(): Room {
  if (iii.env.windowClass !== 'wide' || low()) return 'phone'
  return iii.env.width >= 1080 ? 'desk' : 'fold'
}

/**
 * One of the columns that fill the page between them, `of` it wide. Never as
 * a number of its own on a phone or a tablet: an iPad says that the page is as
 * wide as what stands in it asks for, and a part of too much asks for more. On
 * a computer a weight follows what is in it, and there it is that number.
 */
export const part = (of: number, all = iii.env.width): { weight?: number; width?: number } =>
  inHand() ? { weight: of } : { width: Math.round(of * all) }
/** The one among them that has what the others leave. */
export const theRest = (of: number): number => (inHand() ? of : 1)

/**
 * Under what is read, always in reach; on a page too low for both it comes
 * after it, in the same scroll. A column of its own, in a page's row too.
 */
export function Footed(props: {
  children: JSX.Element
  foot?: JSX.Element
  gap?: number
  padding?: ScrollProps['padding']
  testTag?: string
}) {
  return (
    // One column of its own: a page may stand beside the list of projects, and there its foot would stand beside it.
    <Column weight={1}>
      <Scroll weight={1}>
        <Column gap={props.gap} padding={props.padding} testTag={props.testTag}>
          {props.children}
        </Column>
        <Show when={low()}>{props.foot}</Show>
      </Scroll>
      <Show when={!low()}>{props.foot}</Show>
    </Column>
  )
}

/**
 * A phone held upright, or a small tablet, where the page of an environment stands beside the list: its line is short,
 * and with larger text a half of it is too little for what a button says.
 */
const upright = () => !low() && (room() === 'phone' || iii.env.width < 800)
/** A button's part of its `Deed`: all of it, but in a short line as wide as its words. */
export const share = () => (upright() ? undefined : 1)
/**
 * What a person can do here, side by side. On an upright phone and a small
 * tablet each is as wide as its words and goes on in the next line where it
 * has no room: a button that changes production always says to which version.
 * One row in every room, so that a page that is turned builds none of them
 * again, and what was open over it stays open.
 */
export const Deeds = (props: {
  children: JSX.Element
  padding?: RowProps['padding']
  visible?: boolean
  testTag?: string
}) => (
  <Row
    gap={8}
    align="center"
    wrap={upright()}
    justify={upright() ? 'center' : 'start'}
    padding={props.padding}
    visible={props.visible ?? true}
    testTag={props.testTag}
  >
    {props.children}
  </Row>
)
/** One of them. `own`: as wide as its words in every room; `line`: a field, with a line of an upright phone to itself. */
export const Deed = (props: { children: JSX.Element; own?: boolean; line?: boolean }) => (
  <Row
    weight={props.own ? undefined : share()}
    width={props.line && upright() && room() === 'phone' ? iii.env.width - 32 : undefined}
  >
    {props.children}
  </Row>
)

/**
 * One of a few that shut each other out. A segment has one line for its
 * words and cuts what doesn't fit, so on a phone they are rows: words that
 * larger text can't shorten to something else. `light`: only what a page
 * shows changes with it, and chips that go on in the next line leave it the room.
 */
export function Choice(props: {
  testTag: string
  options: readonly string[]
  selected: number
  onSelect: (i: number) => void
  compact?: boolean
  light?: boolean
}) {
  return (
    <Show
      when={room() === 'phone'}
      fallback={
        <Segmented
          testTag={props.testTag}
          compact={props.compact}
          options={[...props.options]}
          selected={props.selected}
          onSelect={(i: number) => props.onSelect(i)}
        />
      }
    >
      <Show
        when={props.light}
        fallback={
          <Column testTag={props.testTag}>
            <For each={props.options}>
              {(text, i) => (
                <ListRow
                  testTag={`${props.testTag}:${i()}`}
                  title={text}
                  titleLines={2}
                  selected={i() === props.selected}
                  trailing={<Icon name="check" size={16} visible={i() === props.selected} />}
                  onPress={() => props.onSelect(i())}
                />
              )}
            </For>
          </Column>
        }
      >
        <Row gap={8} wrap testTag={props.testTag}>
          <For each={props.options}>
            {(text, i) => (
              <Chip
                testTag={`${props.testTag}:${i()}`}
                text={text}
                selected={i() === props.selected}
                onPress={() => props.onSelect(i())}
              />
            )}
          </For>
        </Row>
      </Show>
    </Show>
  )
}

// ── Lists ───────────────────────────────────────────────────────────────────

/**
 * A row for each, by its id: a new reading changes what is in a row, never
 * the row. The first ones come at once and the others a few at a time: thirty
 * projects in one go would hold the page for longer than the host allows.
 */
export function Each<T>(props: {
  of: readonly T[]
  id: (item: T) => string
  first?: number
  step?: number
  children: (item: Accessor<T>) => JSX.Element
}) {
  const byId = createMemo(() => new Map(props.of.map((item) => [props.id(item), item])))
  const ids = createMemo<readonly string[]>(() => [...byId().keys()], [], { equals: sameList })
  const [shown, setShown] = createSignal(props.first ?? 6)
  createEffect(() => {
    if (shown() >= ids().length) return
    const soon = setTimeout(() => setShown((n) => n + (props.step ?? 4)), 0)
    onCleanup(() => clearTimeout(soon))
  })
  const now = createMemo<readonly string[]>(() => ids().slice(0, shown()), [], { equals: sameList })
  return (
    <For each={now()}>
      {(id) => {
        // One that is leaving keeps what it had until it is gone.
        const item = createMemo<T>((had) => byId().get(id) ?? (had as T))
        return props.children(item)
      }}
    </For>
  )
}

// ── Projects and environments ───────────────────────────────────────────────

/** Never the red of a failure. */
const HUES: readonly Hue[] = ['purple', 'blue', 'green', 'amber', 'teal']
/** A project's color: by the order they were made, so that a new one changes no other's. */
export function huesOf(projects: readonly Project[]): (projectId: string) => Hue {
  const all = [...projects].sort((a, b) => a.createdAt - b.createdAt || a.id.localeCompare(b.id))
  const at = new Map(all.map((p, i) => [p.id, HUES[i % HUES.length]]))
  return (id) => at.get(id) ?? 'blue'
}

const MARK: Record<State, { icon: IconName; tone: Tone }> = {
  well: { icon: 'circle-check', tone: 'success' },
  failing: { icon: 'square', tone: 'danger' },
  changed: { icon: 'clock', tone: 'muted' },
  quiet: { icon: 'clock', tone: 'faint' },
  back: { icon: 'square', tone: 'danger' },
  part: { icon: 'circle-minus', tone: 'warning' },
  waits: { icon: 'circle-dashed', tone: 'attention' },
  going: { icon: 'loader-circle', tone: 'accent' },
  stopped: { icon: 'circle', tone: 'faint' },
  empty: { icon: 'circle', tone: 'faint' },
  unread: { icon: 'circle-question-mark', tone: 'muted' },
}
/** How it is, as a shape: never a color alone. */
export const StateMark = (props: { state: State; size?: number }) => (
  <Icon
    name={MARK[props.state].icon}
    tone={MARK[props.state].tone}
    size={props.size ?? 16}
    a11yLabel={WORD[props.state]}
  />
)
export const toneOf = (state: State): Tone =>
  state === 'failing' || state === 'back' ? 'danger' : state === 'waits' || state === 'part' ? 'attention' : 'muted'

/** In a hand text may be twice as large: there it is as tall as a small button is, and in less the foot of its letters is cut. */
const tag = () => (inHand() ? undefined : 24)
/**
 * The environment's name: production is filled with the ink wherever it is
 * written, so that nobody touches it by mistake, and the others have only an
 * edge. A Badge is never filled: what the catalogue has in the ink, with the
 * page's own color for its words, is a small primary Button.
 */
export function EnvTag(props: { env: Pick<Env, 'name' | 'production'>; onPress?: () => void }) {
  return (
    <Show
      when={props.env.production}
      fallback={<Chip testTag="tag:other" text={props.env.name} height={tag()} onPress={props.onPress} />}
    >
      <Button testTag="tag:production" kind="primary" small height={tag()} onPress={props.onPress}>
        {props.env.name}
      </Button>
    </Show>
  )
}

/** A narrow column's name: production is filled there too, by its first letters. */
export const ShortTag = (props: { env: Env; onPress?: () => void }) => (
  <EnvTag
    env={{ ...props.env, name: props.env.production && /^production$/i.test(props.env.name) ? 'prod' : props.env.name }}
    onPress={props.onPress}
  />
)

/**
 * How an environment is, in the first line of its pages: the project's dot,
 * the environment and the state in one row. The bar over it says the
 * project's name, and nothing says it twice.
 */
export function How(props: {
  env: Env
  hue: Hue
  world: World
  /** Where no bar says whose it is. */
  named?: boolean
  /** When the trouble began, where the page reads it closer than the list does. */
  since?: number | null
  /** Another sentence, where the page is about something else than how it is now. */
  children?: JSX.Element
}) {
  const state = () => props.world.state(props.env)
  const fails = () => state() === 'failing'
  const quiet = () => props.world.fresh(props.env)?.quiet
  /** It goes on, and didn't only happen then. */
  const goes = () => (fails() ? 'Failing' : quiet() ? WORD.quiet : null)
  const since = () =>
    fails()
      ? (props.since ?? beganAt(props.world.bars(props.env), props.world.known(props.env.id).vitals, props.env))
      : (quiet() ?? (state() === 'changed' ? liveOf(props.env) : null))
  const long = () => short(Math.max(0, now() - (since() ?? 0)))
  const apart = () => !!props.named && isLong(props.env)
  const Name = () => (
    <>
      <StatusDot hue={props.hue} />
      <Text role="strong" maxLines={1}>
        {props.env.project}
      </Text>
    </>
  )
  return (
    <Column gap={6} testTag="how">
      <Show when={apart()}>
        <Row gap={8} align="center">
          <Name />
        </Row>
      </Show>
      <Row gap={8} align="center" wrap>
        <Show when={!apart()}>
          <Show when={props.named} fallback={<StatusDot hue={props.hue} />}>
            <Name />
          </Show>
        </Show>
        <EnvTag env={props.env} />
        <Show when={!props.children} fallback={props.children}>
          <Row
            gap={8}
            align="center"
            wrap
            a11yLabel={
              since() === null ? WORD[state()] : goes() ? `${goes()} for ${long()}` : `${WORD[state()]}, ${long()} ago`
            }
          >
            <StateMark state={state()} />
            <Text role="smallStrong" tone={toneOf(state())}>
              {since() === null ? WORD[state()] : goes() ? `${goes()} since` : `${WORD[state()]} at`}
            </Text>
            <Show when={since()}>
              {(at) => (
                <>
                  <Timestamp at={at()} style="time" role="code" tone={toneOf(state())} />
                  <Small testTag="for">{goes() ? `for ${long()}` : `${long()} ago`}</Small>
                </>
              )}
            </Show>
          </Row>
        </Show>
      </Row>
    </Column>
  )
}

/** Whether both names don't fit one short line: then each has its own, so that neither is cut to nothing. */
export const isLong = (e: Pick<Env, 'project' | 'name'>): boolean => e.project.length + e.name.length > 22

/** A project and one of its environments; the environment is left to a line of its own when both are long. */
export function EnvName(props: { env: Env; hue: Hue; state?: State; strong?: boolean }) {
  return (
    <Row gap={8} align="center" weight={1}>
      <Show when={props.state}>{(s) => <StateMark state={s()} />}</Show>
      <Text role={props.strong ? 'strong' : 'body'} maxLines={1}>
        {props.env.project}
      </Text>
      <Show when={!isLong(props.env)}>
        <EnvTag env={props.env} />
      </Show>
    </Row>
  )
}

/** How a moment reads after "at" or "since": the hour, and its day as well when it isn't of today. */
export const hourOf = (at: number | null | undefined): TimeStyle => (isFar(at ?? now(), now()) ? 'dateTime' : 'time')
/** The words before it: an hour is "at" 2:46 PM, and "on" Dec 22, 2:46 PM. */
export const atOrOn = (words: string, at: number | null | undefined): string =>
  hourOf(at) === 'time' ? words : words.replace(/ at$/, ' on')
/**
 * Some words and the moment they are about, as one thing for a screen reader:
 * a moment alone is a stop of its own, read with its whole date. Where both
 * have no room in one line the moment has the next one: it is never cut.
 * `line`: always in one, for where something stands beside it. An iPhone gives
 * what wraps all the width that is left.
 */
export const Dated = (props: {
  words: string
  at: number | null | undefined
  style?: TimeStyle
  tone?: Tone
  strong?: boolean
  line?: boolean
  testTag?: string
}) => (
  <Row
    gap={4}
    align="center"
    wrap={!props.line}
    testTag={props.testTag}
    a11yLabel={props.at ? whenHeard(props.words, now() - props.at) : props.words}
  >
    <Text
      visible={!!props.words}
      role={props.strong ? 'strong' : 'small'}
      tone={props.tone ?? 'muted'}
      maxLines={props.line ? 1 : undefined}
    >
      {props.words}
    </Text>
    <Timestamp
      at={props.at}
      style={props.style ?? 'dateTime'}
      role={props.strong ? 'strong' : 'small'}
      tone={props.tone ?? 'muted'}
    />
  </Row>
)

/** What nobody can say yet of a version that just came, and when there will be a word. */
export const Until = (props: { of: Fresh; lines?: number }) => (
  <Column gap={2} testTag="fresh">
    <Text role="small" tone="secondary" maxLines={props.lines ?? 4}>
      {props.of.says}
    </Text>
    <Show when={props.of.due}>
      {(at) => (
        <Show
          when={!props.of.late}
          fallback={<Small testTag="first-count">Its first count comes in the next minutes</Small>}
        >
          <Dated testTag="first-count" words="Its first count comes after" at={at()} style={hourOf(at())} />
        </Show>
      )}
    </Show>
  </Column>
)

// ── Holding ─────────────────────────────────────────────────────────────────

/** How long a finger stays before it counts, after the quarter of a second the host waits. */
export const HOLD_MS = 700

/** What a button sends: `send` is given `what`, and reads nothing by itself. */
export interface Sends<A extends readonly unknown[], R> {
  what: readonly [...A]
  send: (...what: A) => R | Promise<R>
  /** What came of it, and what was sent: the page may be another one by then, or none. */
  onSent?: (came: R, ...what: A) => void
}
export const sendNow = async <A extends readonly unknown[], R>(of: Sends<A, R>, what = of.what): Promise<void> => {
  const sent = what as unknown as A
  const came = await of.send(...sent)
  of.onSent?.(came, ...sent)
}
const CHANGED = 'It changed meanwhile. Nothing was sent.'
/**
 * What changes production: held, not tapped. Letting go before the time, or
 * moving away, does nothing; a tap says how it works.
 *
 * A hold is of what the button said when the finger came down: what is sent
 * is taken then. The page is read again meanwhile, and nobody sees the words
 * change under `Keep holding…`: when the button says or sends another thing
 * by the end, or isn't there any more, nothing is sent, and that is said.
 */
export function HoldButton<A extends readonly unknown[], R>(
  props: Sends<A, R> & {
    children: string
    /** Whether it changes production: a tap says so. */
    production: boolean
    kind?: 'primary' | 'destructive' | 'outline' | 'secondary'
    icon?: IconName
    small?: boolean
    loading?: boolean
    /** Nobody knows yet what became of the last one, and one more would be a second one: what is waited for (`waitsFor`). */
    looking?: string | null
    /** It stands beside others and has no room for all of that: a line near it says it. */
    brief?: boolean
    enabled?: boolean
    weight?: number
    testTag?: string
  },
) {
  const [holding, setHolding] = createSignal(false)
  let timer: ReturnType<typeof setTimeout> | undefined
  /** The words, what is sent, and its mark, as they were when the finger came down. */
  let held: { says: string; what: Sends<A, R>['what']; mark: string } | null = null
  const enabled = () => (props.enabled ?? true) && !props.loading && !props.looking
  const stop = () => {
    clearTimeout(timer)
    held = null
    setHolding(false)
  }
  onCleanup(() => {
    if (held) toast(CHANGED, 'error')
    stop()
  })
  return (
    <Button
      testTag={props.testTag}
      kind={props.kind ?? 'primary'}
      icon={props.icon}
      small={props.small}
      weight={props.weight}
      loading={props.loading}
      enabled={enabled()}
      a11yLabel={props.looking || `${props.children}. Press and hold.`}
      onPress={() => toast(props.production ? 'Press and hold: this changes production' : 'Press and hold')}
      onHold={(phase) => {
        if (phase !== 'start') return void (phase === 'back' ? undefined : stop())
        clearTimeout(timer)
        held = { says: props.children, what: props.what, mark: markOf(props.what) }
        setHolding(true)
        timer = setTimeout(() => {
          const then = held
          stop()
          if (!then || !enabled() || then.says !== props.children || then.mark !== markOf(props.what))
            return toast(iii.env.online ? CHANGED : 'The engine isn’t connected. Nothing was sent.', 'error')
          void sendNow(props, then.what)
        }, HOLD_MS)
      }}
    >
      {props.looking ? (props.brief ? 'No answer yet' : props.looking) : holding() ? 'Keep holding…' : props.children}
    </Button>
  )
}

// ── When it can't be read ───────────────────────────────────────────────────

/** What couldn't be read, or is old, over a page that still works. */
export function Silence(props: { world: World }) {
  // With nothing read at all the page itself says so.
  const old = () => (props.world.projects().length ? props.world.silent() : [])
  const offline = () => !iii.env.online
  return (
    <Column visible={offline() || old().length > 0}>
      <Show when={offline()}>
        <StatusPanel
          testTag="offline"
          variant="warn"
          padding={[8, 16]}
          headline="This is from before"
          detail="The engine isn’t connected. Nothing here moves until it is."
        />
      </Show>
      <Show when={!offline() && old().length > 0}>
        <Unread
          testTag="silent"
          text={`Couldn’t read ${old().length === 1 ? old()[0].team.name : `${old().length} teams`}: ${why(old()[0].error)}`}
          at={old()[0].at}
          onAgain={() => again((k) => k.startsWith('summary'))}
        />
      </Show>
    </Column>
  )
}

/** A name and what it is worth, one figure of a few side by side. */
export function Figure(props: { value: string; label: string; tone?: Tone; testTag?: string; onPress?: () => void }) {
  return (
    <Column gap={2} weight={1} testTag={props.testTag}>
      <Text
        role="heading"
        tone={props.tone}
        maxLines={1}
        width={-1}
        testTag={props.onPress && `${props.testTag}:open`}
        onPress={props.onPress}
      >
        {props.value}
      </Text>
      {/* Both are pressed, as wide as their share: together they are as tall as a finger. */}
      <Small maxLines={2} width={-1} tone={props.tone ? 'secondary' : 'muted'} onPress={props.onPress}>
        {props.label}
      </Small>
    </Column>
  )
}

/** What is said beside something bigger. */
export const Small = (props: Parameters<typeof Text>[0]) => <Text role="small" tone="muted" {...props} />

/**
 * How wide each of `n` is that stand side by side where a row breaks: a dp less
 * than its share, for a screen rounds every one of them up, and gaps too.
 */
export const apiece = (width: number, n: number, gap: number): number => Math.floor((width - gap * (n - 1)) / n) - 1

/** A small heading over a part of a page. In large text what is beside it goes under it, whole. */
export function Heading(props: { title: string; aside?: string }) {
  return (
    <Row gap={12} align="center" justify="spaceBetween" wrap>
      <Text role="micro" tone="muted" maxLines={2}>
        {props.title}
      </Text>
      <Small maxLines={2} visible={!!props.aside}>
        {props.aside ?? ''}
      </Small>
    </Row>
  )
}

/** A secret that may stand among real lines: said where one may be read, and kept in sight there. */
export const Unhidden = (props: { text: string | null | undefined }) => (
  <Text role="small" tone="warning" visible={!!props.text} testTag="unhidden">
    {props.text ?? ''}
  </Text>
)
