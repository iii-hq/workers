/** An agent at work, or what came of it: what it is at, its question, what it did there, and what was seen since. */

import {
  type Accessor,
  Button,
  Chart,
  Column,
  Countdown,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  type Hue,
  type JSX,
  type JsonObject,
  onMount,
  Page,
  Row,
  Scroll,
  Show,
  Spacer,
  Spinner,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { openUrl } from '../actions'
import { openLog } from '../doors'
import {
  type Changed,
  type Feed,
  freeOne,
  type Given,
  type Hand,
  isOpen,
  type Numbered,
  proofOf,
  sentenceOf,
  sentSoFar,
  stageOf,
  stretchOf,
  watchedTo,
} from '../model/agents'
import type { Deployment, Env, Group, Usage, Vitals } from '../model/api'
import { endOf, isCounted, slice } from '../model/day'
import { shutText, timesText, usualText, wrong } from '../model/logs'
import { saidAsk } from '../model/logs-read'
import { tellingFirst } from '../model/moment'
import { beganText, marksIn, wentLive } from '../model/versions'
import { grouped, HOUR, lasting, many, TOO_OLD, why } from '../model/words'
import {
  again,
  copyOf,
  deploymentsAsk,
  FN,
  feedAsk,
  givenAsk,
  groupsAsk,
  handoffsAsk,
  now,
  usageAsk,
  useRead,
  useStream,
  useWorld,
  vitalsAsk,
  type World,
} from '../store'
import {
  Acts,
  Again,
  ANSWER,
  Ask,
  atFoot,
  Hour,
  Loose,
  Measured,
  OwnWords,
  Reins,
  Saw,
  StageMark,
  Stretch,
  ToChat,
  toneOfVerify,
  useAnswers,
  useQuestions,
} from '../ui/agent'
import { along } from '../ui/along'
import { Axis, DayBars, Marks } from '../ui/clock'
import { EnvFrame } from '../ui/envframe'
import { high } from '../ui/field'
import { groupToShow, Memory, memoryTitle } from '../ui/moment'
import { about, Heading, How, hourOf, low, part, room, Small, TONE, theRest, Unhidden } from '../ui/parts'
import { FileRow, OpenChanges, type Pair, pairOf } from '../ui/version'

export function AgentPage(props: { params: JsonObject }) {
  const id = String(props.params.id ?? '')
  const [env, setEnv] = createSignal<readonly string[]>([])
  const world = useWorld(env)
  const all = useRead<readonly Hand[]>(() => (world.can(FN.handoffs) ? handoffsAsk : null))
  // One handed over just now isn't in a list read before that: only a newer one can say that it is gone.
  const born = Date.now()
  const gone = () => !!all().value && (all().at ?? 0) >= born
  onMount(() => {
    if (!h()) again((key) => key === handoffsAsk.key)
  })
  const h = createMemo(() => all().value?.find((x) => x.handoff === id))
  const place = createMemo(() => h()?.environmentId)
  // Its day is read by the quarter of an hour, whatever it is.
  createEffect(() => setEnv(place() ? [place() as string] : []))
  const deployments = useRead<readonly Deployment[]>(() => {
    const e = world.env(h()?.environmentId)
    return e ? deploymentsAsk(e) : null
  })
  const numbered: Numbered = (d) => {
    const found = deployments().value?.find((x) => x.id === d)
    return found ? `#${found.number}` : null
  }
  const free = createMemo(() => mayNow(h(), world))
  return (
    <Show
      when={h()}
      fallback={
        <Page testTag="agent" title="An agent">
          <Show
            when={gone() || all().error || (world.look().value && !world.can(FN.handoffs))}
            fallback={<Spinner padding={24} />}
          >
            <EmptyState
              testTag="no-hand"
              icon="folder-x"
              title={gone() ? 'It isn’t here any more' : 'It can’t be read'}
              description={
                gone() ? 'This computer keeps the newest ones only.' : all().error ? why(all().error) : TOO_OLD
              }
            />
          </Show>
        </Page>
      }
    >
      {(hand) => (
        <EnvFrame
          world={world}
          id={hand().environmentId ?? ''}
          testTag="agent"
          tree={false}
          actions={
            <Show when={room() === 'desk' && world.env(hand().environmentId)}>
              {(e) => (
                <Row gap={14} align="center" width={free() ? besideName(free()?.let?.stranger) : undefined}>
                  <Column weight={1} align="end" visible={!!free()}>
                    <Loose of={free()} line />
                  </Column>
                  <Reins of={hand()} env={e()} world={world} numbered={numbered} small />
                </Row>
              )}
            </Show>
          }
        >
          {(e, hue) => (
            <Work of={hand} world={world} env={e} hue={hue} all={() => deployments().value ?? []} numbered={numbered} />
          )}
        </EnvFrame>
      )}
    </Show>
  )
}

interface Shared {
  of: Accessor<Hand>
  world: World
  env: Accessor<Env>
  hue: Accessor<Hue>
  all: Accessor<readonly Deployment[]>
  numbered: Numbered
}

function Work(props: Shared) {
  const h = () => props.of()
  const desk = () => room() === 'desk'
  const kept = useRead<{ given: Given | null }>(() => (props.world.can(FN.brief) ? givenAsk(h().handoff) : null))
  /** Its brief says more; where it can't be read, the hand-off still says when it was. */
  const given = createMemo((): Given | null => {
    const of = h().moment
    return kept().value?.given ?? (of && { ...of, said: [], unread: 0 })
  })
  useStream(() => (isOpen(h()) ? props.env() : undefined))
  const asks = () => stageOf(h()) === 'asks'
  const answers = useAnswers()
  const was = createMemo(() => {
    const one = freeOne(h(), props.world.free())
    return one?.now ? null : one
  })
  const Did = () => (
    <Acts
      of={h()}
      env={props.env()}
      all={props.all()}
      numbered={props.numbered}
      trouble={given()?.deployment}
      was={was()}
    />
  )
  const Asks = () => (
    <Show when={asks() && h().mine}>
      <Ask of={h()} world={props.world} hue={props.hue()} onPicked={desk() ? setPicked : undefined} answers={answers} />
    </Show>
  )
  // With a question its lines move with its options: over them, or beside them on a desk.
  const [picked, setPicked] = createSignal<string | null>(null)
  const Test = () => (
    <Show when={(desk() || !asks()) && h().measure}>
      {(m) => (
        <Measured
          of={m()}
          hue={props.hue()}
          picked={picked()}
          height={desk() ? tall(high() - 560, 240, 360) : undefined}
        />
      )}
    </Show>
  )
  /** A desk has a third part for what it changed and measured, once there is any. */
  const third = () => desk() && !!(h().changed || h().measure)
  const After = () => (
    <>
      <Its {...props} />
      <Test />
    </>
  )
  const Then = () => (
    <>
      <Says of={h()} world={props.world} />
      {/* A question that can’t be answered here has the way there already. */}
      <Show when={!asks() || props.world.can(FN.answer)}>
        <ToChat of={h()} />
      </Show>
    </>
  )
  return (
    <Column weight={1}>
      <Show
        when={room() !== 'phone'}
        fallback={
          <Scroll weight={1}>
            <Column gap={22} padding={[16, 16, 24, 16]}>
              <Head {...props} />
              <Asks />
              <Show when={low()}>
                <Foot {...props} given={given()} />
              </Show>
              <Trial {...props} given={given()} />
              <Did />
              <After />
              <Then />
              <Got given={given()} all={props.all()} />
            </Column>
          </Scroll>
        }
      >
        <Column padding={desk() ? [20, 24, 16, 24] : [16, 20, 12, 20]}>
          <Head {...props} />
        </Column>
        <Divider />
        <Row weight={1} align="stretch">
          <Side of={third() ? 0.38 : 0.5} rest>
            <Trial {...props} given={given()} />
            <Got given={given()} all={props.all()} drawn={desk() && props.world.can(FN.said)} />
            <Show when={!desk()}>
              <After />
            </Show>
          </Side>
          <Divider vertical />
          <Side of={third() ? 0.31 : 0.5}>
            <Asks />
            <Did />
            <Then />
          </Side>
          <Show when={third()}>
            <Divider vertical />
            <Side of={0.31}>
              <After />
            </Side>
          </Show>
        </Row>
      </Show>
      {/* While words are typed they have the foot: it waits for them, and has nothing to be stopped in. */}
      <Show
        when={asks() && h().mine && atFoot() && answers.writing()}
        fallback={
          <Show when={!low()}>
            <Foot {...props} given={given()} />
          </Show>
        }
      >
        <Divider />
        <OwnWords answers={answers} />
      </Show>
    </Column>
  )
}
/** So much of the page. `rest`: what the others leave of it. */
const Side = (props: { of: number; rest?: boolean; children: JSX.Element }) => (
  <Column {...(props.rest ? { weight: theRest(props.of) } : part(props.of))}>
    <Scroll weight={1}>
      <Column gap={22} padding={[18, 20, 24, 20]}>
        {props.children}
      </Column>
    </Scroll>
  </Column>
)

/** What a desk has room for, between what is too little and what is no more use. */
const tall = (room: number, least: number, most: number): number => Math.round(Math.min(most, Math.max(least, room)))
/** The two graphs share what the page has over the log and what it was given. */
const GRAPHS = 640

/** What it is at, from across the room, and what shows it. */
function Head(props: Shared) {
  const h = () => props.of()
  const stage = () => stageOf(h())
  const proof = () => {
    const sent = stage() === 'stopped' ? sentSoFar(h(), props.numbered) : null
    return sent ? `${sent}. That stays as it is.` : proofOf(h(), now())
  }
  const asks = () => stage() === 'asks'
  const since = () => (asks() ? h().since : h().startedAt)
  const questions = useQuestions(h, props.world)
  /** What the person has to think about is the title: its question. Of a few at once, how many there are. */
  const question = () => {
    if (!asks()) return null
    const all = questions()
    return all && all.length > 1 ? null : (all?.[0]?.text ?? h().question)
  }
  const sentence = () =>
    asks() ? ((questions()?.length ?? 1) > 1 ? `It asks you ${questions()?.length} things` : ANSWER) : null
  const size = () => (room() === 'phone' ? 28 : 26)
  return (
    <Column gap={8} testTag="head">
      <How env={props.env()} hue={props.hue()} world={props.world}>
        <StageMark of={h()} />
        <Text role="small" tone="muted" maxLines={1}>
          {`${h().mine ? 'An agent' : h().by ? `${h().by}’s agent` : 'Another person’s agent'}${asks() ? ' asks' : h().mine ? ', for you' : ''}, since`}
        </Text>
        <Hour at={since()} />
      </How>
      <Row gap={16} align="start">
        <Show
          when={question()}
          fallback={
            <Text role="title" size={size()} maxLines={4} weight={1} testTag="sentence">
              {sentence() ?? sentenceOf(h(), props.numbered)}
            </Text>
          }
        >
          {/* Its own words: plain, and smaller where there are many of them. */}
          {(q) => (
            <Text role="large" size={q().length > 110 ? 20 : size()} weight={1} testTag="question">
              {q()}
            </Text>
          )}
        </Show>
        <Show when={stage() === 'watching' && !h().verify?.restarting && h().verify}>
          {(v) => <Countdown testTag="left" until={v().until} role="code" size={26} />}
        </Show>
      </Row>
      <Text tone="secondary" maxLines={4} visible={!!proof()} testTag="proof">
        {proof()}
      </Text>
      <Show when={h().verify}>{(v) => <Saw of={v()} />}</Show>
      {/* What was handed over: a line of the log at times, so never bold. */}
      <Small maxLines={3} testTag="about">
        {`About: ${h().title}`}
      </Small>
      <Show when={h().reachNote && isOpen(h())}>
        <Text role="small" tone="attention" maxLines={5} testTag="reach-note">
          {h().reachNote ?? ''}
        </Text>
      </Show>
    </Column>
  )
}

/** The graph of the trouble, before and after what the agent put there, with the time it is watched drawn under it. */
function Trial(props: Shared & { given: Given | null }) {
  const env = () => props.env()
  const day = createMemo(() => props.world.bars(env()))
  const v = () => props.of().verify
  const span = createMemo(() => {
    const g = props.given
    return g && isCounted(day()) ? stretchOf(g, v(), now(), day()) : null
  })
  const vitals = useRead<Vitals>(() => (span() ? vitalsAsk(env()) : null))
  const usage = useRead<Usage>(() => (span() ? usageAsk(env()) : null))
  const groups = useRead<readonly Group[]>(() => (span() ? groupsAsk(env()) : null))
  return (
    <Show when={span()}>
      {(s) => {
        const bars = createMemo(() => slice(day(), s().from, s().to))
        const past = createMemo(() => ({ from: s().from, to: Math.min(s().to, endOf(bars())) }))
        /** How much of it is still to come. */
        const left = () => Math.min(0.9, Math.max(0, (s().to - past().to) / (s().to - s().from)))
        const group = createMemo(() => {
          const named = groups().value?.find((g) => g.name === props.given?.group)
          return named ?? groupToShow(groups().value, usage().value, vitals().value, past())
        })
        /** What is still to come has its room at the right, and nothing in it. */
        const Past = (row: { children: JSX.Element }) => (
          <Row width={-1}>
            {along([<Column weight={1 - left()}>{row.children}</Column>, <Spacer weight={Math.max(0.0001, left())} />])}
          </Row>
        )
        return (
          <Column gap={6} testTag="trial">
            <Marks
              versions={marksIn(props.all(), s(), s().to)}
              span={s()}
              width={room() === 'phone' ? about(32) : about(40, room() === 'desk' ? 0.38 : 0.5)}
              serving={env().current?.id ?? null}
            />
            <Past>
              <DayBars
                testTag="trial-requests"
                bars={bars()}
                hue={props.hue()}
                height={room() === 'phone' ? 96 : room() === 'fold' ? 120 : tall((high() - GRAPHS) * 0.45, 120, 220)}
                at={null}
                label="Requests, before and after"
              />
            </Past>
            <Show when={group() && usage().value && group()}>
              {(g) => (
                <Column gap={4} padding={[6, 0, 0, 0]}>
                  <Small maxLines={1}>{memoryTitle(g())}</Small>
                  <Past>
                    <Memory
                      usage={usage().value}
                      vitals={vitals().value}
                      span={past()}
                      at={null}
                      group={g()}
                      height={room() === 'desk' ? tall((high() - GRAPHS) * 0.55, 104, 280) : 64}
                    />
                  </Past>
                </Column>
              )}
            </Show>
            <Show when={room() === 'desk' && props.world.can(FN.said)}>
              <Strips env={env()} span={past()} wide={1 - left()} />
            </Show>
            {/* What couldn’t be looked for wasn’t watched. */}
            <Show when={(v()?.state !== 'not_known' || v()?.seen) && v()}>
              {(w) => (
                <Column gap={4} padding={[6, 0, 0, 0]} testTag="watched">
                  <Row gap={4} align="center">
                    <Small>{w().state === 'verifying' ? 'Watched until' : 'It was watched until'}</Small>
                    <Timestamp
                      testTag="watched-at"
                      at={watchedTo(w(), now())}
                      style={hourOf(watchedTo(w(), now()))}
                      role="codeSmall"
                      tone="muted"
                    />
                  </Row>
                  <Stretch
                    span={s()}
                    from={w().since}
                    to={watchedTo(w(), now())}
                    done={w().state === 'verifying' ? (now() - w().since) / Math.max(1, w().until - w().since) : 1}
                    tone={toneOfVerify(w())}
                    label={`Watched for ${lasting(watchedTo(w(), now()) - w().since)}`}
                  />
                </Column>
              )}
            </Show>
            <Axis span={s()} at={null} every={day().every} />
          </Column>
        )
      }}
    </Show>
  )
}

/** The log of the same stretch, each thing once, on the clock of the graphs over it. */
function Strips(props: { env: Env; span: { from: number; to: number }; wide: number }) {
  const said = useRead(() => saidAsk(props.env, props.span))
  const telling = createMemo(() => tellingFirst(said().value?.sentences ?? [], 4))
  return (
    <Show when={telling().length}>
      <Column gap={8} padding={[8, 0, 0, 0]} testTag="strips">
        <Small>{`${many(said().value?.total ?? said().value?.read ?? 0, 'line')} of log, each thing once`}</Small>
        <Show when={shutText(said().value?.unhidden)}>
          {(text) => (
            <>
              <Unhidden text={text()} />
              <Row>
                <Button testTag="open-log" kind="outline" small onPress={() => openLog?.(props.env, props.span)}>
                  Open the log
                </Button>
              </Row>
            </>
          )}
        </Show>
        <For each={telling()}>
          {(s) => (
            <Column gap={2}>
              <Row gap={8} align="center">
                <Small maxLines={1}>{s.who}</Small>
                <Text role="codeSmall" tone="secondary" maxLines={1} weight={1}>
                  {usualText(s)}
                </Text>
                <Small maxLines={1}>{s.state === 'new' ? `new, ${timesText(s.count)}` : timesText(s.count)}</Small>
              </Row>
              <Row width={-1}>
                {along([
                  <Chart
                    kind="bar"
                    weight={props.wide}
                    height={16}
                    series={[...s.buckets]}
                    tones={s.buckets.map(() => (wrong(s.level) ? TONE[s.level] : 'dim'))}
                    a11yLabel={`${usualText(s)}, ${timesText(s.count)}`}
                  />,
                  <Spacer weight={Math.max(0.0001, 1 - props.wide)} />,
                ])}
              </Row>
            </Column>
          )}
        </For>
      </Column>
    </Show>
  )
}

/** What it changed in the code, line by line: of the version it became, before that of its own copy, and where that can't be read only its files. */
function Its(props: Shared) {
  const h = () => props.of()
  const [file, setFile] = createSignal<string | null>(null)
  const pair = createMemo((): Pair | null => {
    const act = h().acts.find((a) => a.action === 'deploy' && a.deployment)
    const [to, from] = [act?.deployment, act?.undo]
    if (to && from && props.numbered(to) && props.numbered(from)) return pairOf(props.world, props.env(), from, to)
    return props.world.can(FN.copy) && !h().changed?.pull ? copyOf(h()) : null
  })
  /** What its list says, by name and how much of each. */
  const Names = (names: { of: Changed; bare?: boolean }) => (
    <Column gap={6}>
      <Show when={!names.bare}>
        <Heading
          title="ITS CHANGE"
          aside={`${many(names.of.count, 'file')}, +${grouped(names.of.added)} −${grouped(names.of.removed)}`}
        />
      </Show>
      <For each={names.of.files.slice(0, 8)}>
        {(f) => <FileRow path={f.path} added={f.added} removed={f.removed} />}
      </For>
      <Small visible={names.of.count > 8}>{`And ${grouped(names.of.count - 8)} more`}</Small>
      <Small visible={!names.of.pull} testTag="no-lines">
        Its copy of the code can’t be read from here.
      </Small>
    </Column>
  )
  return (
    <Show when={h().changed}>
      {(c) => (
        <Column gap={10} testTag="its-change">
          <Show when={pair()} fallback={<Names of={c()} />}>
            {(p) => (
              <OpenChanges
                of={p()}
                title="ITS CHANGE"
                most={8}
                file={file()}
                onFile={setFile}
                otherwise={() => <Names of={c()} bare />}
              />
            )}
          </Show>
          <Show when={c().pull}>
            {(p) => (
              <Row>
                <Button
                  testTag="its-pull"
                  kind="outline"
                  small
                  icon="git-pull-request"
                  onPress={() => openUrl(p().url)}
                >
                  {`Pull request #${p().number}`}
                </Button>
              </Row>
            )}
          </Show>
        </Column>
      )}
    </Show>
  )
}

const WHO = { agent: 'It says', person: 'You said', tool: 'It ran' } as const
/** The last things said in its chat. */
function Says(props: { of: Hand; world: World }) {
  const feed = useRead<Feed>(() =>
    props.world.can(FN.feed) && props.of.session && isOpen(props.of) ? feedAsk(props.of.handoff) : null,
  )
  return (
    <Show when={feed().value?.lines.length}>
      <Column gap={10} testTag="says">
        <Heading title="IN ITS CHAT" />
        <For each={feed().value?.lines}>
          {(l) => (
            <Column gap={2}>
              <Small>{WHO[l.role]}</Small>
              <Text
                role={l.role === 'tool' ? 'codeSmall' : 'body'}
                tone={l.role === 'tool' ? 'muted' : 'secondary'}
                maxLines={6}
              >
                {l.text}
              </Text>
            </Column>
          )}
        </For>
      </Column>
    </Show>
  )
}

/** What it was given with the problem. */
function Got(props: {
  given: Given | null
  all: readonly Deployment[]
  /** The log is drawn over it: its lines aren't said twice. */
  drawn?: boolean
}) {
  // The one it was given may have come since: how long after is a fact, and what it had to do with it nobody knows.
  const change = (g: Given) => {
    const own = wentLive(props.all).find((d) => d.id === g.deployment)
    const ms = (own?.finishedAt ?? 0) - g.from
    return ms > 0 ? `#${own?.number} went live ${lasting(ms)} after that.` : beganText(props.all, g.from, 24 * HOUR)
  }
  return (
    <Show when={props.given}>
      {(g) => (
        <Column gap={8} testTag="got">
          <Heading title="WHAT IT WAS GIVEN" />
          <Row gap={4} align="center" wrap>
            <Timestamp at={g().from} style="dateTime" role="small" />
            <Small>{`and ${lasting(g().to - g().from)} from there`}</Small>
          </Row>
          <Show when={change(g())}>
            {(text) => (
              <Text role="small" tone="secondary" maxLines={2}>
                {text()}
              </Text>
            )}
          </Show>
          <For each={props.drawn ? [] : g().said.slice(0, 4)}>
            {(s) => (
              <Column gap={2}>
                <Text role="codeSmall" maxLines={3}>
                  {s.text}
                </Text>
                <Small maxLines={1}>
                  {[s.worker, many(s.count, 'time'), s.isNew ? 'new' : null].filter((x) => x).join(' · ')}
                </Small>
              </Column>
            )}
          </For>
          <Small visible={g().unread > 0}>
            {`${many(g().unread, 'thing')} couldn’t be read for it, and it was told so.`}
          </Small>
        </Column>
      )}
    </Show>
  )
}

/**
 * What stands in a desk's bar is as wide as this and no wider, and in it the words have what Stop leaves: a bar gives
 * its things all they ask for, and the last of them goes off the screen. Both leave the narrowest desk, 1080, room for
 * the page's name, and the longer words take from it. Not a part of the page's width: an iPad says that a page
 * is as wide as its bar asks for.
 */
const besideName = (stranger: string | null | undefined): number => (stranger ? 868 : 600)
/** That it may act on production, beside its Stop; that it could is with what it did. */
const mayNow = (h: Hand | undefined, world: World) => {
  const one = h && freeOne(h, world.free())
  return one?.now ? one : null
}

/** Always in reach: how far it goes and Stop while it works, and another go once it is over. On a phone on its side it stands after the question, with what scrolls. */
function Foot(props: Shared & { given: Given | null }) {
  const h = () => props.of()
  const again = () => !isOpen(h()) && h().mine && !!props.given && props.world.canHand()
  const small = () => room() !== 'desk'
  const reins = () => isOpen(h()) && h().mine && small()
  const free = createMemo(() => (small() ? mayNow(h(), props.world) : null))
  return (
    <Show when={reins() || again() || free()}>
      <Show when={!low()}>
        <Divider />
      </Show>
      <Column padding={low() ? 0 : [12, 16, reins() ? 0 : 12, 16]} visible={!!free()}>
        <Loose of={free()} />
      </Column>
      <Row align="center" padding={low() ? 0 : [12, 16]} visible={reins() || again()} testTag="foot">
        <Show
          when={again() && props.given}
          fallback={<Reins of={h()} env={props.env()} world={props.world} numbered={props.numbered} />}
        >
          {(g) => (
            <Again
              of={h()}
              given={g()}
              env={props.env()}
              world={props.world}
              weight={room() === 'phone' ? 1 : undefined}
            />
          )}
        </Show>
      </Row>
    </Show>
  )
}
