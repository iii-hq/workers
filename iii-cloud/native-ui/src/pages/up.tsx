/**
 * The way up: the commits one environment runs and the next one doesn't
 * have, on the stems of what each has. A person stops at one of them; what
 * those need there is asked for first, and what happens after is said before
 * anything does.
 */

import {
  type Accessor,
  Button,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  Icon,
  iii,
  type JsonObject,
  Row,
  Scroll,
  Show,
  Spinner,
  Steps,
  Text,
  Timestamp,
  untrack,
} from '@iii-dev/native-ui'
import { isBusy, openUrl, pullRequest, sendUp, takenUp, takeUp, upKey } from '../actions'
import { mayChange } from '../actions-inside'
import type { Commit, Env, Project } from '../model/api'
import {
  asksYes,
  broughtAll,
  byPull,
  type Crossing,
  crossing,
  type Fact,
  isSame,
  needTitle,
  onlyIn,
  type Review,
  upSteps,
  upTitle,
  waysUp,
} from '../model/up'
import { isGoing, type Ready } from '../model/versions'
import { and, many, why } from '../model/words'
import { commitsAsk, FN, planAsk, useCanWrite, useRead, useReads, useWorld, type World } from '../store'
import { Brick, bricksIn, Hatch, ROW, Shell } from '../ui/bricks'
import { EnvFrame } from '../ui/envframe'
import { Lack } from '../ui/lack'
import { EnvTag, Footed, Heading, HoldButton, room, Small } from '../ui/parts'

export function UpPage(props: { params: JsonObject }) {
  const p = (name: string) => (typeof props.params[name] === 'string' ? String(props.params[name]) : null)
  const world = useWorld()
  const [at, setAt] = createSignal({ from: p('from'), to: p('to') })
  const project = createMemo(() => world.projects().find((x) => x.id === p('project')) ?? null)
  const ways = createMemo(() => (project() ? waysUp(project() as Project) : []))
  const way = createMemo(() => ways().find((w) => w.from.id === at().from && w.to.id === at().to) ?? ways()[0] ?? null)
  return (
    <EnvFrame
      world={world}
      id={way()?.to.id ?? project()?.envs[0]?.id ?? p('to') ?? ''}
      testTag="up"
      alone
      onSelect={(id) => {
        const next = ways().find((w) => w.from.id === id) ?? ways().find((w) => w.to.id === id)
        if (next) setAt({ from: next.from.id, to: next.to.id })
        else iii.nav.push('env', { id })
      }}
    >
      {() => (
        // Beside the list of projects on a desk: one column, so that nothing of it stands beside the rest of it.
        <Column weight={1}>
          <Show
            when={way()}
            fallback={
              <EmptyState
                testTag="no-way"
                icon="git-branch"
                title="Nothing to bring from here"
                description={
                  project()?.repository
                    ? 'It takes two environments with a branch each: what one runs is brought to the other.'
                    : 'Its code is sent from a computer or your CI, so there are no commits to bring.'
                }
              />
            }
          >
            {(w) => (
              <Going
                way={w}
                ways={ways()}
                world={world}
                onWay={(next) => setAt({ from: next.from.id, to: next.to.id })}
              />
            )}
          </Show>
        </Column>
      )}
    </EnvFrame>
  )
}

/** How many commits stand in the list before the rest is asked for. */
const SHOWN = 10
/** Of the ones that are only further back, so many: they aren't what this page is about. */
const BEFORE = 3

interface Line {
  commit: Commit
  /** Of the ones that wait; missing: it is only in an environment before. */
  i?: number
  where?: string
}

function Going(props: { way: Accessor<Ready>; ways: readonly Ready[]; world: World; onWay: (w: Ready) => void }) {
  const way = () => props.way()
  const [from, to] = [() => way().from, () => way().to]
  const here = useRead<readonly Commit[]>(() => commitsAsk(from()))
  const there = useRead<readonly Commit[]>(() => commitsAsk(to()))
  /** Another one that goes up to this one: what is only there is said, and brought in a step of its own. */
  const before = createMemo(() => props.ways.find((w) => w.to.id === from().id) ?? null)
  const earlier = useRead<readonly Commit[]>(() => {
    const b = before()
    return b ? commitsAsk(b.from) : null
  })
  const c = createMemo(
    (): Crossing | null =>
      here().value &&
      (there().value || there().error
        ? crossing(here().value ?? [], there().value ?? null, from().current?.sha ?? null, to().current?.sha ?? null)
        : null),
  )
  const ahead = createMemo(() => {
    const b = before()
    return b ? onlyIn(earlier().value ?? [], here().value ?? [], b.from.current?.sha ?? null) : []
  })

  // ── Up to which one ──
  const [stop, setStop] = createSignal<string | null>(null)
  const chosen = createMemo(() => {
    const at = c()?.waiting.findIndex((x) => x.sha === stop()) ?? -1
    return at < 0 ? 0 : at
  })
  const taken = () => (c()?.waiting.length ?? 0) - chosen()
  const sha = () => c()?.waiting[chosen()]?.sha ?? null
  const [all, setAll] = createSignal(false)

  // ── What it does there ──
  const [read, setRead] = createSignal<readonly string[]>([])
  const newest = () => c()?.waiting[0]?.sha ?? null
  const plans = useReads<Review | null>(() =>
    [...new Set([sha(), newest(), ...read()])].flatMap((x) => (x ? [planAsk(to(), x)] : [])),
  )
  const reviewOf = (x: string | null) => (x ? (plans().get(`plan ${to().id} ${x}`)?.value ?? null) : null)
  const review = createMemo(() => reviewOf(sha()))
  const unread = () => {
    const kept = sha() ? plans().get(`plan ${to().id} ${sha()}`) : undefined
    return kept?.value ? null : (kept?.error ?? null)
  }
  const brought = createMemo(() => broughtAll(c() ?? { waiting: [], more: false }, reviewOf(newest()), reviewOf))
  createEffect(() => {
    const next = brought().read
    if (next.join() !== untrack(read).join()) setRead(next)
  })

  const lines = createMemo((): Line[] => {
    const waiting = c()?.waiting ?? []
    return [
      ...ahead()
        .slice(-BEFORE)
        .map((commit) => ({ commit, where: before()?.from.name })),
      ...waiting.slice(0, all() ? undefined : SHOWN).map((commit, i) => ({ commit, i })),
    ]
  })
  /** What the page has beside the tree, and how much of it is for what they need there. */
  const main = () => iii.env.width - (room() === 'desk' ? 250 : 0)
  const needs = () => Math.round(room() === 'desk' ? Math.min(400, Math.max(320, main() * 0.33)) : main() * 0.48)
  const Table = () => (
    <Stems
      wide={room() === 'phone' ? main() - 32 : main() - needs() - 48}
      way={way()}
      before={before()?.from ?? null}
      lines={lines()}
      crossing={c() as Crossing}
      chosen={chosen()}
      hidden={(c()?.waiting.length ?? 0) - lines().filter((l) => l.i !== undefined).length}
      facts={brought().by}
      onStop={(x) => setStop(x)}
      onAll={() => setAll(true)}
    />
  )
  const Head = () => (
    <Column gap={6}>
      <Row gap={8} align="center" wrap={room() === 'phone'} testTag="way">
        <EnvTag env={from()} />
        <Icon name="arrow-right" size={16} tone="muted" />
        <EnvTag env={to()} />
        <Text role="small" tone="muted" maxLines={2} weight={room() === 'phone' ? undefined : 1}>
          {servesText(to())}
        </Text>
      </Row>
      <Text role="title" size={room() === 'phone' ? 28 : 26} maxLines={3} testTag="up-title">
        {upTitle(way(), c() as Crossing, taken())}
      </Text>
      <Small visible={(c()?.waiting.length ?? 0) > 1} testTag="how">
        {chosen() ? 'The ones above it stay. Press another to stop there.' : 'Press one to stop there.'}
      </Small>
    </Column>
  )
  const Others = () => (
    <Column gap={12}>
      <Show when={ahead().length ? before() : null}>
        {(b) => (
          <Row gap={12} align="center" testTag="only-before">
            <Text role="small" tone="muted" weight={1} maxLines={3}>
              {`${many(ahead().length, 'more', 'more')} ${ahead().length > 1 ? 'are' : 'is'} only in ${b().from.name}.`}
            </Text>
            <Button testTag="to-before" kind="outline" small onPress={() => props.onWay(b())}>
              {`${b().from.name} to ${b().to.name}`}
            </Button>
          </Row>
        )}
      </Show>
      <Show when={c()?.only.length}>
        <Column gap={2} testTag="only-there">
          <Heading title={`ONLY IN ${to().name}`.toUpperCase()} />
          <For each={c()?.only.slice(0, 3) ?? []}>
            {(x) => (
              <Small maxLines={2}>{`${x.message || x.sha.slice(0, 7)}. It didn’t pass through ${from().name}.`}</Small>
            )}
          </For>
        </Column>
      </Show>
    </Column>
  )
  const Side = () => <Needs way={way()} review={review()} error={unread()} taken={taken()} world={props.world} />
  const Foot = () => (
    <Send
      way={way()}
      world={props.world}
      commits={here().value}
      sha={sha() as string}
      taken={taken()}
      review={review()}
      reading={!review() && !unread()}
    />
  )
  const pad = () => (room() === 'phone' ? 16 : 24)
  return (
    <Show
      when={c()}
      fallback={
        <Show when={here().error} fallback={<Spinner padding={32} />}>
          <EmptyState
            testTag="no-commits"
            icon="git-branch"
            title="Its commits couldn’t be read"
            description={why(here().error)}
          />
        </Show>
      }
    >
      <Show
        when={c()?.waiting.length}
        fallback={
          <Scroll weight={1}>
            <Column gap={24} padding={[16, pad(), 24, pad()]}>
              <Head />
              <Small testTag="nothing-up">
                {c()?.more
                  ? 'What it runs is older than the commits iii cloud gives, or it came from somewhere else.'
                  : 'Nothing waits between the two.'}
              </Small>
              <Others />
            </Column>
          </Scroll>
        }
      >
        <Show
          when={room() !== 'phone'}
          fallback={
            <Footed
              gap={20}
              padding={[12, 16, 24, 16]}
              foot={
                <>
                  <Divider />
                  <Column padding={[12, 16]}>
                    <Foot />
                  </Column>
                </>
              }
            >
              <Head />
              <Table />
              <Side />
              <Others />
            </Footed>
          }
        >
          <Row weight={1} align="stretch">
            {/* Told in numbers: a weight beside a longer text isn't kept by every host. */}
            <Column width={main() - needs()}>
              <Scroll weight={1}>
                <Column gap={20} padding={24}>
                  <Head />
                  <Table />
                  <Others />
                </Column>
              </Scroll>
            </Column>
            <Divider vertical />
            <Column weight={1}>
              <Scroll weight={1}>
                <Column padding={24}>
                  <Side />
                </Column>
              </Scroll>
              <Divider />
              <Column padding={[12, 24]}>
                <Foot />
              </Column>
            </Column>
          </Row>
        </Show>
      </Show>
    </Show>
  )
}

/** `#212 serves, #214 is on its way`. */
function servesText(e: Env): string {
  const [now, next] = [e.current, e.latest]
  return [
    now ? `#${now.number} serves` : 'Nothing serves',
    next && isGoing(next)
      ? `#${next.number} is on its way`
      : next?.status === 'needs_action'
        ? `#${next.number} waits`
        : '',
  ]
    .filter((x) => x)
    .join(', ')
}

// ── The stems ───────────────────────────────────────────────────────────────

/** The least a stem takes: `#213` in twice the text, as a number that is cut is another one. */
const WHOLE = 56
/** What the name of a commit has before a stem grows: most are whole in it. */
const NAMES = 340
const numberOf = (e: Env): string => (e.current ? `#${e.current.number}` : 'none')
const shortName = (e: Env): string => (e.production && /^production$/i.test(e.name) ? 'prod' : e.name)

function Stems(props: {
  /** The room for all of it: what the names of the commits leave is for the stems. */
  wide: number
  way: Ready
  before: Env | null
  lines: readonly Line[]
  crossing: Crossing
  chosen: number
  hidden: number
  facts: ReadonlyMap<string, readonly Fact[]>
  onStop: (sha: string) => void
  onAll: () => void
}) {
  const h = () => (room() === 'desk' ? ROW.low : ROW.tall)
  const { from, to } = props.way
  const envs = (): Env[] => [...(props.before ? [props.before] : []), props.way.from, props.way.to]
  const cell = () => Math.max(WHOLE, Math.floor((props.wide - NAMES) / envs().length))
  const across = () => bricksIn(h(), cell() - 34)
  const side = () => (across() > 1 ? 'start' : 'center')
  /** The last row stands for all that is older: every stem goes on in it. */
  const last = () => props.lines.length
  const topOf = (e: Env): number => {
    if (e.id === props.way.to.id) return last()
    const at = props.lines.findIndex((l) => isSame(l.commit.sha, e.current?.sha))
    return at < 0 ? last() : at
  }
  /** Where the target would get to. */
  const reach = () => props.lines.findIndex((l) => l.i === props.chosen)
  const headAt = (e: Env): number => (e.id === props.way.to.id ? reach() : topOf(e)) - 1
  const Name = (of: { env: Env }) => {
    const target = () => of.env.id === props.way.to.id
    const version = () => (target() ? `+${props.crossing.waiting.length - props.chosen}` : numberOf(of.env))
    const Named = () => (
      <Text role="small" tone={target() ? 'default' : 'muted'} maxLines={1}>
        {across() > 1 ? of.env.name : shortName(of.env)}
      </Text>
    )
    return (
      <Column
        width={cell()}
        height={h()}
        align={side()}
        justify="end"
        padding={[0, 0, 4, 0]}
        testTag={`stem:${of.env.id}`}
      >
        <Show
          when={across() > 1}
          fallback={
            <>
              <Named />
              <Text role="codeSmall" maxLines={1}>
                {version()}
              </Text>
            </>
          }
        >
          <Text role="code" size={20} maxLines={1} overflow="clip">
            {version()}
          </Text>
          <Named />
        </Show>
      </Column>
    )
  }
  const Cell = (of: { env: Env; row: number }) => {
    const target = () => of.env.id === props.way.to.id
    const line = () => props.lines[of.row]
    const lacks = () => props.facts.get(line()?.commit.sha ?? '')?.some((f) => f.stops)
    const press = () => {
      const sha = line()?.commit.sha
      if (sha) props.onStop(sha)
    }
    return (
      <Show when={headAt(of.env) !== of.row} fallback={<Name env={of.env} />}>
        <Column width={cell()} height={h()} align={side()}>
          <Show when={of.row >= topOf(of.env)}>
            <Brick
              h={h()}
              n={across()}
              tone={target() ? 'default' : 'secondary'}
              label={target() ? `${of.env.name} has it` : null}
            />
          </Show>
          <Show when={target() && of.row >= reach() && of.row < last()}>
            <Show
              when={lacks()}
              fallback={<Shell h={h()} n={across()} label={`${of.env.name} would get it`} onPress={press} />}
            >
              <Hatch h={h()} n={across()} label={`${of.env.name} lacks what it needs`} onPress={press} />
            </Show>
          </Show>
        </Column>
      </Show>
    )
  }
  /** Those it goes through, beside the one it is about. */
  const others = () => envs().slice(0, -1)
  const Cells = (at: { row: number }) => {
    /** What is drawn there, for who doesn't see it: `staging, #213. dev has it`. */
    const said = () => {
      const heads = others().filter((e) => headAt(e) === at.row)
      const has = others().filter((e) => at.row >= topOf(e))
      return [
        ...heads.map((e) => `${e.name}, ${numberOf(e)}`),
        ...(has.length ? [`${and(has.map((e) => e.name))} ${has.length === 1 ? 'has' : 'have'} it`] : []),
      ].join('. ')
    }
    return (
      <>
        <Row gap={0} testTag={`have:${at.row}`} a11yLabel={said() || undefined}>
          <For each={others()}>{(e) => <Cell env={e} row={at.row} />}</For>
        </Row>
        <Cell env={props.way.to} row={at.row} />
      </>
    )
  }
  return (
    <Column gap={0} testTag="stems">
      <Row gap={0} align="end">
        <Column weight={1} />
        <Cells row={-1} />
      </Row>
      <For each={props.lines}>
        {(l, row) => {
          const out = () => l.i === undefined || l.i < props.chosen
          const facts = () => props.facts.get(l.commit.sha) ?? []
          const press = () => (l.i === undefined ? undefined : () => props.onStop(l.commit.sha))
          return (
            <Row gap={0} align="center" height={h()} testTag={`up:${l.commit.sha}`}>
              <Column weight={1} gap={0} padding={[0, 10, 0, 0]}>
                <Text
                  testTag={`stop:${l.commit.sha}`}
                  a11yLabel={l.i === undefined ? undefined : `Stop at ${l.commit.message || l.commit.sha.slice(0, 7)}`}
                  tone={out() ? 'faint' : 'default'}
                  maxLines={1}
                  onPress={press()}
                >
                  {l.commit.message || l.commit.sha.slice(0, 7)}
                </Text>
                <Show
                  when={l.where === undefined && !facts().length}
                  fallback={
                    <Text
                      role="small"
                      tone={facts().some((f) => f.stops) && !out() ? 'attention' : out() ? 'faint' : 'muted'}
                      maxLines={1}
                      onPress={press()}
                    >
                      {l.where ? `only in ${l.where}` : and(facts().map((f) => f.text))}
                    </Text>
                  }
                >
                  <Row gap={4} align="center">
                    <Text role="small" tone={out() ? 'faint' : 'muted'} maxLines={1} onPress={press()}>
                      {`${l.commit.author ?? l.commit.sha.slice(0, 7)},`}
                    </Text>
                    <Timestamp at={l.commit.at} style="short" role="small" tone={out() ? 'faint' : 'muted'} />
                  </Row>
                </Show>
              </Column>
              <Cells row={row()} />
            </Row>
          )
        }}
      </For>
      <Divider />
      <Row gap={0} align="center" height={h()} testTag="rest">
        <Column weight={1} gap={0} padding={[0, 10, 0, 0]}>
          <Show
            when={props.hidden}
            fallback={
              <>
                <Text maxLines={1}>{props.crossing.more ? 'Older ones aren’t shown' : 'The rest is the same'}</Text>
                <Small maxLines={1}>
                  {props.crossing.only.length
                    ? `but ${props.crossing.only.length} only in ${to.name}`
                    : props.crossing.more
                      ? `there are more in ${from.name}`
                      : (props.crossing.base?.message ?? '')}
                </Small>
              </>
            }
          >
            <Row>
              <Button testTag="all-up" kind="ghost" small onPress={() => props.onAll()}>
                {`Show ${props.hidden} more`}
              </Button>
            </Row>
          </Show>
        </Column>
        <Cells row={last()} />
      </Row>
    </Column>
  )
}

// ── What it needs there ─────────────────────────────────────────────────────

function Needs(props: { way: Ready; review: Review | null; error: Error | null; taken: number; world: World }) {
  const r = () => props.review
  return (
    <Column gap={20} testTag="needs">
      <Column gap={4}>
        <Text role="title" size={room() === 'phone' ? 20 : 26} maxLines={2} testTag="need-title">
          {r() || props.error ? needTitle(props.way.to, r()) : `Reading what ${props.way.to.name} needs…`}
        </Text>
        <Show when={props.error}>{(e) => <Small maxLines={3}>{why(e())}</Small>}</Show>
      </Column>
      <For each={r()?.blocks ?? []}>
        {(text) => (
          <Row gap={8} align="start" testTag="block">
            <Icon name="triangle-alert" size={16} tone="danger" />
            <Text role="small" weight={1} maxLines={6}>
              {text}
            </Text>
          </Row>
        )}
      </For>
      <For each={r()?.lacks ?? []}>
        {(x) => <Lack name={x.name} readers={x.readers} to={props.way.to} from={props.way.from} world={props.world} />}
      </For>
      <For each={r()?.replaces ?? []}>
        {(x) => (
          <Column gap={2} testTag={`replaces:${x.setting}`}>
            <For each={x.words.length ? x.words : [x.setting]}>
              {(w) => (
                <Text role="code" maxLines={2}>
                  {w}
                </Text>
              )}
            </For>
            <Small maxLines={3}>
              {`The file sets ${x.setting}, and somebody set it by hand in ${props.way.to.name}. The file wins.`}
            </Small>
          </Column>
        )}
      </For>
      <Column gap={10} testTag="after">
        <Heading title="WHAT HAPPENS THEN" />
        <Steps testTag="after-steps" items={upSteps(props.way, props.taken, r())} />
      </Column>
    </Column>
  )
}

// ── The button ──────────────────────────────────────────────────────────────

function Send(props: {
  way: Ready
  world: World
  commits: readonly Commit[] | null
  sha: string
  taken: number
  review: Review | null
  reading: boolean
}) {
  const to = () => props.way.to
  const canWrite = useCanWrite()
  /** The one its environment runs is what every other screen speaks of: the same pull request. */
  const upTo = () => (isSame(props.sha, props.way.from.current?.sha) ? undefined : props.sha)
  const done = () => takenUp(props.way, upTo())
  const opened = () => {
    const d = done()
    return d && 'number' in d ? d : null
  }
  const failed = () => {
    const d = done()
    return d && 'failed' in d ? d.failed : null
  }
  const lacks = () => props.review?.lacks ?? []
  /** Who can give what is missing does it first; for anybody else the rest needn't wait. */
  const first = () => lacks().length > 0 && mayChange(props.world, to())
  const yes = () => asksYes(props.review)
  const number = () => many(props.taken, 'commit')
  const phone = () => room() === 'phone'
  /** How many go is said by the button, and on a phone, where larger text would cut that off it, under it. */
  const sends = () =>
    phone() && !opened() && !first() && (byPull(props.way) ? props.world.can(FN.promote) && !failed() : canWrite())
  const says = () => {
    const o = opened()
    if (o) return `It is open. ${to().name} changes when somebody merges it, on GitHub.`
    if (first()) return `${to().name} would stop there and wait for it.`
    if (byPull(props.way)) return `Nothing changes in ${to().name} until it is merged, on GitHub.`
    if (!canWrite()) return 'It can’t be sent from here: this worker only reads.'
    if (yes().length) return `You say yes to this: ${and(yes())}.`
    return to().current ? `#${to().current?.number} serves until it is ready.` : 'Nothing serves there so far.'
  }
  const github = () => pullRequest(props.way)
  return (
    <Column gap={8} testTag="send">
      <Show when={failed()}>
        {(text) => (
          <Text role="small" tone="danger" maxLines={4} testTag="send-failed">
            {text()}
          </Text>
        )}
      </Show>
      <Row>
        <Show
          when={opened()}
          fallback={
            <Show
              when={!first()}
              fallback={
                <Button testTag="first" kind="primary" weight={1} enabled={false}>
                  {lacks().length === 1 ? 'Give the secret first' : `Give the ${lacks().length} values first`}
                </Button>
              }
            >
              <Show
                when={byPull(props.way)}
                fallback={
                  <Show when={canWrite() && props.review}>
                    {(review) => (
                      <HoldButton
                        testTag="send-up"
                        production={to().production}
                        weight={1}
                        loading={isBusy(upKey(props.way, props.sha))}
                        enabled={iii.env.online && !review().blocks.length}
                        onHeld={() =>
                          void sendUp(props.way, props.sha, review()).then(
                            (id) => id && iii.nav.push('deploy', { env: to().id, id }),
                          )
                        }
                      >
                        {phone() ? `Hold to send to ${shortName(to())}` : `Hold to send ${number()} to ${to().name}`}
                      </HoldButton>
                    )}
                  </Show>
                }
              >
                <Show
                  when={props.world.can(FN.promote) && !failed()}
                  fallback={
                    <Button
                      testTag="on-github"
                      kind="primary"
                      weight={1}
                      trailingIcon="arrow-up-right"
                      onPress={() => github() && openUrl(github() as string)}
                    >
                      Open it on GitHub
                    </Button>
                  }
                >
                  <Button
                    testTag="open-pull"
                    kind="primary"
                    icon="git-pull-request"
                    weight={1}
                    enabled={iii.env.online}
                    loading={isBusy(upKey(props.way, upTo()))}
                    onPress={() => void takeUp(props.way, props.commits, upTo())}
                  >
                    {phone() ? 'Open a pull request' : `Open a pull request with ${number()}`}
                  </Button>
                </Show>
              </Show>
            </Show>
          }
        >
          {(pr) => (
            <Button
              testTag="pull"
              kind="primary"
              weight={1}
              trailingIcon="arrow-up-right"
              onPress={() => openUrl(pr().url)}
            >
              {`Pull request #${pr().number}`}
            </Button>
          )}
        </Show>
      </Row>
      <Small align="center" maxLines={4} testTag="send-says">
        {`${sends() ? `It takes ${number()}. ` : ''}${says().replace(/^./, (x) => x.toUpperCase())}`}
      </Small>
    </Column>
  )
}
