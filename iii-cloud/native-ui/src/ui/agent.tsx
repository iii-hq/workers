/**
 * An agent's work, in the pieces its page and the lists share: what it is at,
 * how far it may go with Stop beside it, its question, what it did, and
 * what was seen since. What the agent wrote is plain text: never bold, never
 * followed, never what a button of this app says.
 */

import {
  type Accessor,
  Button,
  Card,
  Chart,
  Checkbox,
  Chip,
  Column,
  createEffect,
  createMemo,
  createSignal,
  For,
  type Hue,
  Icon,
  IconButton,
  type IconName,
  type JSX,
  Meter,
  onCleanup,
  Row,
  type Setter,
  Sheet,
  Show,
  Spacer,
  Spinner,
  StatusDot,
  Text,
  Timestamp,
  type Tone,
  untrack,
} from '@iii-dev/native-ui'
import {
  answerKey,
  backKey,
  goBack,
  isBusy,
  openChat,
  type Problem,
  reachKey,
  sendAnswer,
  setReach,
  stopAgent,
  stopKey,
  versionKey,
  waitsFor,
} from '../actions'
import { named } from '../change'
import {
  type Acted,
  actNote,
  actSays,
  answerText,
  type Feed,
  type Free,
  factsOf,
  givenOn,
  type Hand,
  isItself,
  isOpen,
  type Measure,
  type Moment,
  type Numbered,
  onlyReads,
  placeIn,
  type Question,
  type Reach,
  SHORT,
  type Stage,
  stageOf,
  thenText,
  undoOf,
  usedUp,
  type Verify,
} from '../model/agents'
import { type Deployment, type Env, str } from '../model/api'
import { oneLine } from '../model/text'
import { called, grouped, HOUR, why } from '../model/words'
import { FN, feedAsk, now, toast, useCanWrite, useRead, useSeen, type World } from '../store'
import { along } from './along'
import type { Span } from './clock'
import { Field, usePressed } from './field'
import { FIX_THERE, HandButton, limits, ONLY_READ, openAgent, prepares, type Way, Ways } from './hand'
import { atOrOn, Dated, Each, Heading, HoldButton, hourOf, low, room, Small } from './parts'

/** What each stage looks like, and what it is called at the end of its row. */
type Look = readonly [icon: IconName, tone: Tone, short: string]
const AT_WORK: Look = ['loader-circle', 'accent', 'At work']
const BACK: Look = ['square', 'danger', 'Came back']
const DONE: Look = ['circle-check', 'muted', 'Done']
const UNKNOWN: Look = ['circle-question-mark', 'attention', 'Not known']
const LOOKS: Record<Stage, Look> = {
  starting: AT_WORK,
  looking: AT_WORK,
  preparing: AT_WORK,
  acting: AT_WORK,
  waiting: AT_WORK,
  maybe: UNKNOWN,
  asks: ['message-circle-question-mark', 'attention', 'Asks you'],
  watching: ['eye', 'accent', 'Not seen so far'],
  quiet: ['circle-question-mark', 'attention', 'Quiet'],
  back: BACK,
  came_back: BACK,
  // What is over, and never a check: nobody can see that it is gone.
  not_seen: ['eye', 'muted', 'Not seen again'],
  not_known: ['circle-question-mark', 'muted', 'Not known'],
  yours: ['circle-dashed', 'attention', 'Yours to deploy'],
  changed: DONE,
  nothing: ['circle', 'faint', 'Changed nothing'],
  stopped: ['circle-minus', 'faint', 'Stopped'],
}
export const lookOf = (h: Hand): Look => LOOKS[stageOf(h)]
export const StageMark = (props: { of: Hand }) => (
  <Icon name={lookOf(props.of)[0]} tone={lookOf(props.of)[1]} size={16} />
)

// ── How far it may go ───────────────────────────────────────────────────────

/** Where nothing is production, preparing a fix is deploying it. */
const REACH: Record<Reach, { squares: string; word: string; says: string }> = {
  look: { squares: '■□□', word: 'Reads', says: 'It only reads now.' },
  prepare: { squares: '■■□', word: 'Prepares', says: 'It prepares now, and you deploy.' },
  production: { squares: '■■■', word: 'Deploys', says: 'It deploys by itself now.' },
}
const reachOf = (h: Hand) => REACH[h.reach === 'prepare' && !h.production ? 'production' : h.reach]
/** `■■□ Prepares` */
const reachText = (h: Hand): string => `${reachOf(h).squares} ${reachOf(h).word}`
/** How far it may go, on a hand-off's line: its squares are for who sees them. */
export const Goes = (props: { of: Hand }) => (
  <Small visible={isOpen(props.of)} testTag="goes" a11yLabel={reachOf(props.of).word}>
    {reachText(props.of)}
  </Small>
)
/** Stops it with one press, whatever it is at. */
function StopIt(props: { of: Hand; world: World; numbered: Numbered; small?: boolean; weight?: number }) {
  return (
    <Show when={props.of.mine && props.world.can(FN.stop)}>
      <Button
        testTag="stop"
        kind="outline"
        icon="circle-stop"
        small={props.small}
        weight={props.weight}
        loading={isBusy(stopKey(props.of))}
        onPress={() => void stopAgent(props.of, props.numbered, whereOf(props.world, props.of))}
      >
        Stop it
      </Button>
    </Show>
  )
}

const whereOf = (world: World, h: Hand): string | undefined => {
  const env = world.env(h.environmentId)
  return env && called(env)
}
export const Hour = (props: { at: number | null }) => (
  <Timestamp at={props.at} style={hourOf(props.at)} role="small" tone="muted" />
)

/** One that may act on production is never silent about it, nor one that could: which screen let it, and when. */
export function Loose(props: { of: Free | null | undefined; onPress?: () => void; line?: boolean }) {
  return (
    <Show when={props.of}>
      {(f) => (
        <Column gap={2} align="start" testTag={f().now ? 'loose' : 'was-loose'}>
          <Text role="small" tone={f().now ? undefined : 'secondary'} onPress={props.onPress}>
            {f().now ? 'It may deploy to production.' : 'It could deploy to production. It no longer can.'}
          </Text>
          <Show when={f().let}>
            {(l) => (
              <Row gap={4} align="center" wrap={!props.line}>
                <Dated
                  words={hourOf(l().at) === 'time' ? 'Given at' : 'Given'}
                  at={l().at}
                  style={hourOf(l().at)}
                  line={props.line}
                />
                {/* A hand-off begun on the computer and given production from the phone is one of these too: nobody is blamed. */}
                <Small
                  visible={!!givenOn(l())}
                  weight={props.line && l().stranger ? 1 : undefined}
                  maxLines={props.line ? 1 : undefined}
                >
                  {givenOn(l()) ?? ''}
                </Small>
                <Text
                  role="small"
                  visible={!!l().stranger && f().now && f().hand.mine}
                  maxLines={props.line ? 1 : undefined}
                >
                  Not you? Stop it.
                </Text>
              </Row>
            )}
          </Show>
        </Column>
      )}
    </Show>
  )
}

/** The first thing of the first page: each agent that may act on production, whichever screen let it, with Stop. */
export function LooseCards(props: { world: World; hue: (projectId: string) => Hue }) {
  return <Cards of={props.world.free().filter((f) => f.now)} world={props.world} hue={props.hue} testTag="loose-ones" />
}
/**
 * With the agents, after what needs the person: the last one that could and no longer can, for a day or until this
 * device puts it away; then the one before it.
 */
export function WereLoose(props: { world: World; hue: (projectId: string) => Hue }) {
  const seen = useSeen()
  const last = createMemo(() => props.world.free().find((f) => !f.now && seen.isNew(givenKey(f))))
  const of = createMemo(() => [last()].flatMap((f) => f ?? []))
  return (
    <Cards
      of={of()}
      world={props.world}
      hue={props.hue}
      testTag="were-loose"
      onPutAway={(f) => seen.see(givenKey(f))}
    />
  )
}
function Cards(props: {
  of: readonly Free[]
  world: World
  hue: (projectId: string) => Hue
  testTag: string
  onPutAway?: (f: Free) => void
}) {
  const place = (f: Free) => props.world.env(f.hand.environmentId)
  const nameOf = (f: Free) => place(f)?.project ?? f.project
  const All = () => (
    <Each of={props.of} id={(f) => f.hand.handoff}>
      {(f) => (
        <Card padding={[12, 14]} width={room() === 'desk' ? 420 : -1}>
          <Row gap={12} align="center">
            <Column weight={1} gap={6}>
              <Row gap={8} align="center">
                <Show when={f().now || f().hand.whole}>
                  <StageMark of={f().hand} />
                </Show>
                <Show when={place(f())}>{(e) => <StatusDot hue={props.hue(e().projectId)} />}</Show>
                <Text role="small" maxLines={1} onPress={() => openAgent(f().hand.handoff)}>
                  {nameOf(f()) ? `An agent on ${nameOf(f())}` : 'An agent'}
                </Text>
              </Row>
              <Loose of={f()} onPress={() => openAgent(f().hand.handoff)} />
            </Column>
            <Show
              when={props.onPutAway}
              fallback={<StopIt of={f().hand} world={props.world} numbered={() => null} small />}
            >
              {(put) => <IconButton testTag="put-away" icon="x" label="Put away" onPress={() => put()(f())} />}
            </Show>
          </Row>
        </Card>
      )}
    </Each>
  )
  return (
    <Show when={props.of.length}>
      {/* As wide as the page under each other: an iPhone makes a Card in a Row that wraps no wider than its words. */}
      <Show
        when={room() === 'desk'}
        fallback={
          <Column gap={8} testTag={props.testTag}>
            <All />
          </Column>
        }
      >
        <Row gap={8} wrap testTag={props.testTag}>
          <All />
        </Row>
      </Show>
    </Show>
  )
}
/** Each time it was given is one thing to put away. */
const givenKey = (f: Free) => `${f.hand.handoff}@${f.let?.at ?? 0}`

/** How far it may go, and Stop: always in sight while it works, and never on somebody else's. */
export function Reins(props: { of: Hand; env: Env; world: World; numbered: Numbered; small?: boolean }) {
  const h = () => props.of
  const [open, setOpen] = createSignal(false)
  const [note, setNote] = createSignal<string | null>(null)
  const [going, setGoing] = createSignal<Reach | null>(null)
  const busy = () => isBusy(reachKey(h()))
  let here = true
  onCleanup(() => {
    here = false
  })
  const go = async (reach: Reach, of: Hand) => {
    setGoing(reach)
    const on = called(props.env)
    const came = await setReach(of, reach, on)
    if (!came) return
    const says = came.is === 'done' ? str(came.gave?.note) : came.says
    // Nobody reads the sheet any more: it is said in passing.
    if (!here) return void toast(named(on, says || came.says), came.is === 'done' ? 'success' : 'error')
    setNote(says)
    if (came.is === 'not_known')
      void came.later.then((x) => x && note() === says && (x.is === 'done' ? close() : setNote(x.says)))
    if (says) return
    toast(came.says, 'success')
    close()
  }
  const close = () => {
    setOpen(false)
    setNote(null)
  }
  const used = () => h().deploys.made
  const fixed = () => onlyReads(h()) || !props.world.can(FN.reach)
  const ways = (): Way[] => {
    const { production } = props.env
    return [
      ...(h().reach === 'look' ? [] : [ONLY_READ]),
      ...(h().reach === 'prepare' ? [] : [prepares(production, production ? 'Prepare it' : FIX_THERE)]),
      ...(production && (h().reach !== 'production' || used() > 0)
        ? [
            {
              reach: 'production',
              wide: 3,
              label:
                h().reach === 'production'
                  ? `Hold to let it deploy ${h().deploys.most} more times`
                  : 'Hold to let it deploy',
            } as const,
          ]
        : []),
    ]
  }
  return (
    <Show when={isOpen(h()) && h().mine}>
      {/* The sheet is beside the row, where it takes no gap. */}
      <Row gap={props.small ? 4 : 8} align="center" weight={props.small ? undefined : 1}>
        <Button
          testTag="reach"
          kind="outline"
          small={props.small}
          weight={props.small ? undefined : 1}
          trailingIcon={fixed() ? undefined : 'chevron-down'}
          enabled={!fixed()}
          a11yLabel={`How far it may go: ${reachOf(h()).word}`}
          onPress={() => setOpen(true)}
        >
          {reachText(h())}
        </Button>
        <StopIt {...props} weight={props.small ? undefined : 1} />
      </Row>
      <Sheet open={open()} title="How far it may go" onDismiss={close}>
        <Column gap={12} testTag="reach-sheet">
          <Text tone="secondary">{reachOf(h()).says}</Text>
          <Show when={note() ?? h().reachNote}>
            {(n) => (
              <Text tone="attention" testTag="reach-note">
                {n()}
              </Text>
            )}
          </Show>
          <Ways
            ways={ways()}
            tag="reach"
            loading={busy() ? going() : null}
            busy={busy()}
            of={[h()]}
            onGo={(to, of) => void go(to, of)}
          />
          <Show when={ways().some((w) => w.reach === 'production')}>
            <Small testTag="reach-means">
              {`By itself it may then deploy to ${called(props.env)}, go back, restart it and set its variables.`}
            </Small>
          </Show>
          <Small>{limits(props.env.production)}</Small>
        </Column>
      </Sheet>
    </Show>
  )
}

// ── Its question ────────────────────────────────────────────────────────────

/** The lines it measured, one for each option: then the options are a dial, and the line moves with it. */
const dialOf = (q: Question, m: Measure | null) =>
  m && q.choices.length > 1 && q.choices.length <= 7 && !q.several
    ? q.choices.every((c) => c.label.length <= SHORT && m.choices.some((x) => x.label === oneLine(c.label, 80)))
    : false

/** What it asks now, as its chat has it; `null` until that is read. The page of one says it at its top. */
export function useQuestions(of: () => Hand, world: World): () => readonly Question[] | null {
  const asks = () => stageOf(of()) === 'asks' && of().mine && world.can(FN.feed) && world.can(FN.answer)
  const feed = useRead<Feed>(() => (asks() ? feedAsk(of().handoff) : null))
  return () => (asks() ? (feed().value?.ask?.questions ?? null) : null)
}

/** What a person has begun to answer. */
interface Answering {
  /** The ones it began with: a later reading of the same question changes nothing under the finger. */
  questions: readonly Question[]
  picked: Accessor<readonly (readonly string[])[]>
  setPicked: Setter<readonly (readonly string[])[]>
  own: Accessor<readonly string[]>
  setOwn: Setter<readonly string[]>
}
export interface Answers {
  (id: string, questions: readonly Question[]): Answering
  /** The question that is being answered in words of one's own, where these are typed at the foot of the page. */
  writing: Accessor<{ id: string; i: number } | null>
  write: (one: { id: string; i: number } | null) => void
  /** Whether that was asked for just now: true once. A page that is turned brings the field back, and no keyboard. */
  asked: () => boolean
}
/** The keyboard takes half of a phone: what is typed stands right over it, at the foot of the page, and not in what scrolls. */
export const atFoot = () => room() === 'phone' && !low()
/** As `useDraft` for a value: the page's, so that an answer is still there when the page is turned. It goes with the page. */
export function useAnswers(): Answers {
  const all = new Map<string, Answering>()
  const [writing, setWriting] = createSignal<{ id: string; i: number } | null>(null)
  const of = (id: string, questions: readonly Question[]): Answering => {
    const had = all.get(id)
    if (had) return had
    const [picked, setPicked] = createSignal<readonly (readonly string[])[]>(
      questions.map((q) =>
        q.choices.flatMap((c) => (c.recommended ? [c.label] : [])).slice(0, q.several ? undefined : 1),
      ),
    )
    const [own, setOwn] = createSignal<readonly string[]>(questions.map(() => ''))
    const one: Answering = { questions, picked, setPicked, own, setOwn }
    all.set(id, one)
    return one
  }
  const { press, pressed } = usePressed()
  return Object.assign(of, {
    writing,
    write: (one: { id: string; i: number } | null) => {
      if (one) press()
      else pressed()
      setWriting(one)
    },
    asked: pressed,
  })
}

const OWN = 'In your own words'
/** An answer in words of one's own, at the foot of its page. What is sent, and what comes of it, stands in the card. */
export function OwnWords(props: { answers: Answers }) {
  const asked = props.answers.asked()
  const at = () => props.answers.writing()
  const draft = () => props.answers(at()?.id ?? '', [])
  return (
    <Show when={at()}>
      {(one) => (
        <Column gap={10} padding={[12, 16]} testTag="own-words">
          <Field
            testTag={`own:${one().i}`}
            placeholder={OWN}
            a11yLabel={OWN}
            autofocus={asked}
            lines={3}
            value={draft().own()[one().i] ?? ''}
            onChange={(text: string) => draft().setOwn((all) => all.map((x, k) => (k === one().i ? text : x)))}
          />
          <Button testTag="own-done" kind="outline" width={-1} onPress={() => props.answers.write(null)}>
            Done
          </Button>
        </Column>
      )}
    </Show>
  )
}

/** The card of its question. On its own page the question is over it, and here is only the answer. */
export function Ask(props: {
  of: Hand
  world: World
  hue: Hue
  /** One of a list: its options and the way to its page, where the rest is. */
  brief?: boolean
  /** Where its lines are drawn beside it: the option they are to show. */
  onPicked?: (label: string | null) => void
  /** The page's (`useAnswers`): the card is drawn again somewhere else when the page is turned. */
  answers: Answers
}) {
  const h = () => props.of
  const feed = useRead<Feed>(() => (props.world.can(FN.feed) ? feedAsk(h().handoff) : null))
  const ask = () => (h().mine && props.world.can(FN.answer) ? feed().value?.ask : null)
  return (
    <Card tone="attention" gap={12} testTag="ask">
      <Show when={props.brief}>
        <Row gap={8} align="center">
          <StageMark of={h()} />
          <Text role="smallStrong" tone="attention" weight={1} maxLines={1}>
            {(ask()?.questions.length ?? 1) > 1
              ? `It asks you ${ask()?.questions.length} things`
              : 'It asks you one thing'}
          </Text>
          <Hour at={h().since} />
        </Row>
      </Show>
      <Show
        when={ask()?.id}
        keyed
        fallback={
          <>
            <Show when={props.brief}>
              <Text role="large" size={20} testTag="question">
                {h().question ?? ANSWER}
              </Text>
            </Show>
            <Show
              when={h().mine && (feed().value || feed().error || !props.world.can(FN.feed))}
              fallback={<Spinner visible={h().mine} />}
            >
              <Small>
                {feed().error ? `Its question can’t be read here: ${why(feed().error)}` : 'It is answered in its chat.'}
              </Small>
              <ToChat of={h()} kind="primary" />
            </Show>
          </>
        }
      >
        {(id: string) => (
          <Questions
            id={id}
            of={h()}
            on={whereOf(props.world, h())}
            hue={props.hue}
            brief={props.brief}
            onPicked={props.onPicked}
            draft={props.answers(id, ask()?.questions ?? [])}
            answers={props.answers}
          />
        )}
      </Show>
    </Card>
  )
}

/** Where its question can't be read. */
export const ANSWER = 'It needs an answer to go on'

function Questions(props: {
  id: string
  of: Hand
  /** Where it works. */
  on: string | undefined
  hue: Hue
  brief?: boolean
  onPicked?: (label: string | null) => void
  draft: Answering
  answers: Answers
}) {
  // Words for a question that is answered already go nowhere.
  if (untrack(props.answers.writing)?.id !== props.id) props.answers.write(null)
  const { questions, picked, setPicked, own, setOwn } = props.draft
  const put = <T,>(all: readonly T[], i: number, v: T): T[] => all.map((x, k) => (k === i ? v : x))
  const toggle = (i: number, label: string, on: boolean) => {
    const rest = questions[i].several ? picked()[i].filter((l) => l !== label) : []
    setPicked((all) => put(all, i, on ? [...rest, label] : rest))
    if (on && !questions[i].several) setOwn((all) => put(all, i, ''))
  }
  const answers = () =>
    questions.map((q, i) => ({ header: q.header, several: q.several, own: own()[i].trim(), picked: picked()[i] }))
  /** What the first question's answer is now; its own words are no option. */
  const first = () => (own()[0].trim() && !questions[0].several ? null : (picked()[0][0] ?? null))
  createEffect(() => props.onPicked?.(first()))
  onCleanup(() => props.onPicked?.(null))
  const ready = () => answers().every((a) => a.own || a.picked.length)
  const SeeIt = () => (
    <Show when={props.brief}>
      <Button testTag="see-work" kind="outline" onPress={() => openAgent(props.of.handoff)}>
        See its work
      </Button>
    </Show>
  )
  /** What was measured, with the option picked, unless it is drawn beside the card or on another page. */
  const Lines = () => (
    <Show when={!props.brief && !props.onPicked && dialOf(questions[0], props.of.measure) && props.of.measure}>
      {(m) => <Measured of={m()} hue={props.hue} picked={first()} />}
    </Show>
  )
  const over = () => props.of.production && props.of.reach === 'production' && usedUp(props.of)
  return (
    <>
      <For each={questions}>
        {(q, i) => {
          const mine = () => (own()[i()].trim() && !q.several ? [] : picked()[i()])
          const dial = () => (i() === 0 && dialOf(q, props.of.measure) ? props.of.measure : null)
          const said = () => q.choices.find((c) => c.label === mine()[0])?.description
          return (
            <Column gap={12} testTag={`question:${i()}`}>
              <Show when={props.brief || questions.length > 1}>
                <Text role="large" size={i() ? undefined : 20} testTag="question">
                  {q.text}
                </Text>
              </Show>
              <Show
                when={dial()}
                fallback={
                  <For each={q.choices}>
                    {(c, k) => (
                      <Column gap={2}>
                        <Checkbox
                          testTag={`choice:${i()}:${k()}`}
                          text={oneLine(c.label, 200)}
                          checked={mine().includes(c.label)}
                          onChange={(on: boolean) => toggle(i(), c.label, on)}
                        />
                        <Small padding={[0, 0, 0, 32]} visible={!!c.description}>
                          {c.description ?? ''}
                        </Small>
                      </Column>
                    )}
                  </For>
                }
              >
                <Show when={!low()}>
                  <Lines />
                </Show>
                {/* Each keeps its whole words however large they are, and with words of one's own none is chosen. */}
                <Row gap={8} wrap testTag="dial">
                  <For each={q.choices}>
                    {(c, k) => (
                      <Chip
                        testTag={`choice:${i()}:${k()}`}
                        selected={mine()[0] === c.label}
                        icon={mine()[0] === c.label ? 'check' : undefined}
                        onPress={() => toggle(i(), c.label, true)}
                      >
                        {oneLine(c.label, SHORT)}
                      </Chip>
                    )}
                  </For>
                </Row>
                <Text tone="secondary" visible={!!said()} testTag="choice-said">
                  {said() ?? ''}
                </Text>
              </Show>
              <Show when={!props.brief || !q.choices.length}>
                <Show
                  when={!props.brief && atFoot()}
                  fallback={
                    <Field
                      testTag={`own:${i()}`}
                      placeholder={q.choices.length ? 'Or in your own words' : OWN}
                      lines={2}
                      value={own()[i()]}
                      onChange={(text: string) => setOwn((all) => put(all, i(), text))}
                    />
                  }
                >
                  <Text visible={!!own()[i()].trim()} testTag={`own-said:${i()}`}>
                    {own()[i()].trim()}
                  </Text>
                  <Button
                    testTag={`write:${i()}`}
                    kind="outline"
                    icon="pencil"
                    width={-1}
                    onPress={() => props.answers.write({ id: props.id, i: i() })}
                  >
                    {own()[i()].trim() ? 'Change your words' : q.choices.length ? 'Or in your own words' : OWN}
                  </Button>
                </Show>
              </Show>
            </Column>
          )
        }}
      </For>
      <Column gap={8}>
        {/* What it sends, and at its other end what comes of it. */}
        <Row gap={12} align="center">
          <Button
            testTag="send-answer"
            kind="primary"
            weight={1}
            enabled={ready()}
            loading={isBusy(answerKey(props.of))}
            onPress={() => void sendAnswer(props.of, props.id, answers(), props.on)}
          >
            {answerText(answers())}
          </Button>
          <Text role="small" testTag="then">
            {thenText(props.of)}
          </Text>
          <Show when={room() === 'fold'}>
            <SeeIt />
          </Show>
        </Row>
        <Small visible={over()} testTag="used-up-then">
          {`It deploys again once you let it, under “${REACH.production.word}”.`}
        </Small>
        {/* A phone, and a column of a desk, have no room for it in one row with the answer. */}
        <Show when={room() !== 'fold'}>
          <SeeIt />
        </Show>
      </Column>
      {/* On its side a phone has the answers first, and what they come to under them. */}
      <Show when={low()}>
        <Lines />
      </Show>
    </>
  )
}

/** Its numbers as lines; with an option picked, that option's line and what it comes to. */
export function Measured(props: { of: Measure; hue: Hue; picked?: string | null; height?: number }) {
  const m = () => props.of
  const choice = () => m().choices.find((c) => c.label === oneLine(props.picked ?? '', 80) && c.points.length > 1)
  const lines = () => [
    ...(choice() ? [{ name: choice()?.label ?? '', points: choice()?.points ?? [] }] : []),
    ...m().series,
  ]
  // Lines of one chart are all as long: what one doesn't have is a gap.
  const long = () => Math.max(...lines().map((l) => l.points.length))
  const most = () => Math.max(...(choice()?.points ?? m().series[0]?.points ?? [0]))
  const unit = () => (m().unit ? `${/^[a-z]/i.test(m().unit) ? ' ' : ''}${m().unit}` : '')
  return (
    <Show when={lines().length > 0}>
      <Column gap={6} testTag="measure">
        <Small maxLines={2}>{[m().title, choice() ? '' : m().series[0]?.name].filter(Boolean).join(': ')}</Small>
        <Text role="strong" testTag="at-most">
          {`${grouped(most())}${unit()} at most${m().limit === null ? '' : `, of ${grouped(m().limit ?? 0)}${unit()}`}`}
        </Text>
        <Chart
          kind="line"
          width={-1}
          height={props.height ?? 140}
          axes
          unit={m().unit || null}
          series={lines().map((l) => Array.from({ length: long() }, (_, i) => l.points[i] ?? null))}
          legend={lines().some((l) => l.name) ? lines().map((l) => l.name) : null}
          hues={lines().map((_, i) => (i === 0 ? props.hue : i === 1 ? 'rose' : 'amber'))}
          labels={m().x.length ? [...m().x] : null}
          min={0}
          max={m().limit === null ? null : Math.max(m().limit ?? 0, ...lines().flatMap((l) => l.points))}
          thresholds={m().limit === null ? null : [{ value: m().limit ?? 0, tone: 'danger' }]}
          a11yLabel={m().title}
        />
      </Column>
    </Show>
  )
}

/** The way to its conversation, where it has one. */
export const ToChat = (props: { of: Hand; kind?: 'primary' | 'outline' }) => (
  <Show when={props.of.mine && props.of.session}>
    {(session) => (
      <Row>
        <Button
          testTag="to-chat"
          kind={props.kind ?? 'outline'}
          icon="message-circle"
          onPress={() => void openChat(session())}
        >
          Open the chat
        </Button>
      </Row>
    )}
  </Show>
)

// ── What it did ─────────────────────────────────────────────────────────────

const WENT: Record<Acted['outcome'], Look> = {
  done: DONE,
  sent: AT_WORK,
  sending: AT_WORK,
  failed: BACK,
  not_sent: LOOKS.stopped,
  unknown: UNKNOWN,
}
/** One line of it. An hour with its day has a line of its own: beside the words it would take their room. */
const Did = (props: {
  at: number | null
  icon: IconName
  tone: Tone
  testTag: string
  aside?: JSX.Element
  children: JSX.Element
}) => {
  const style = () => hourOf(props.at)
  const When = () => <Timestamp at={props.at} style={style()} role="codeSmall" tone="muted" />
  return (
    <Row gap={10} align="start" testTag={props.testTag}>
      <Show when={style() === 'time'}>
        <When />
      </Show>
      <Icon name={props.icon} tone={props.tone} size={14} />
      <Column weight={1} gap={2}>
        <Show when={style() !== 'time'}>
          <When />
        </Show>
        {props.children}
      </Column>
      {props.aside}
    </Row>
  )
}
/** Every act, the newest first: what it changed, its reason, its time. */
export function Acts(props: {
  of: Hand
  env: Env
  all: readonly Deployment[]
  numbered: Numbered
  /** It could act on production, and no longer can. */
  was?: Free | null
  /** The version the trouble was in: going back to it is going back to the trouble. */
  trouble?: string | null
}) {
  const h = () => props.of
  const can = useCanWrite()
  const undo = createMemo(() => (can() && h().mine ? undoOf(h(), props.all) : null))
  const counts = () => props.env.production && (h().reach === 'production' || h().deploys.made > 0)
  return (
    <Column gap={10} testTag="acts">
      <Heading
        title="WHAT IT DID THERE"
        aside={counts() ? `${h().deploys.made} of ${h().deploys.most} deploys to production` : undefined}
      />
      <Text role="small" tone="attention" visible={counts() && isOpen(h()) && usedUp(h())} testTag="used-up">
        It used its deploys, and asks you before another one.
      </Text>
      <Loose of={props.was} />
      <Small visible={!h().acts.length}>{isOpen(h()) ? 'Nothing so far.' : 'Nothing.'}</Small>
      <Show when={h().answered}>
        {(a) => (
          <Did at={a().at} icon="corner-down-right" tone="muted" testTag="answered">
            <Text maxLines={3}>{`${h().mine ? 'You' : (h().by ?? 'Its person')} answered ${a().said}`}</Text>
          </Did>
        )}
      </Show>
      <For each={h().acts}>
        {(a) => (
          <Did
            at={a.at}
            icon={WENT[a.outcome][0]}
            tone={WENT[a.outcome][1]}
            testTag={`act:${a.id}`}
            aside={
              <Show when={undo()?.act.id === a.id && undo()}>
                {(u) => (
                  <HoldButton
                    testTag="undo"
                    production={props.env.production}
                    kind="outline"
                    icon="undo-2"
                    small
                    loading={isBusy(versionKey(props.env))}
                    looking={waitsFor(backKey(props.env), versionKey(props.env))}
                    what={[props.env, { target: u().target, serving: u().serving, served: null }]}
                    send={goBack}
                  >
                    Undo
                  </HoldButton>
                )}
              </Show>
            }
          >
            <Text maxLines={3}>{actSays(a, props.numbered)}</Text>
            <Text role="small" tone="secondary" maxLines={4} visible={!!a.why}>
              {a.why}
            </Text>
            <Text
              role="small"
              tone={a.outcome === 'unknown' ? 'attention' : 'muted'}
              maxLines={4}
              visible={!!actNote(a)}
            >
              {actNote(a) ?? ''}
            </Text>
            <Show when={undo()?.act.id === a.id && undo()}>
              {(u) => (
                <Small testTag="undo-means">
                  {`Undo puts #${u().target.number} back${u().target.id === props.trouble ? ', the one it broke with' : ''}.`}
                </Small>
              )}
            </Show>
          </Did>
        )}
      </For>
    </Column>
  )
}

// ── What was seen since ─────────────────────────────────────────────────────

/** The numbers under the sentence, what to weigh beside them, and when it is looked at again. */
export function Saw(props: { of: Verify }) {
  const v = () => props.of
  const over = () => v().state === 'not_seen' || v().state === 'not_known'
  const [all, setAll] = createSignal(false)
  const more = () => v().doubts.length - FEW
  return (
    <Column gap={4} testTag="saw">
      <Show when={over() && v().seen}>
        {(s) => (
          <Row gap={4} align="center" wrap testTag="seen-from">
            <Small>From</Small>
            <Hour at={s().from} />
            <Small>to</Small>
            <Hour at={s().to} />
          </Row>
        )}
      </Show>
      {/* Since then another version may serve, or it stopped by itself: never that it is there. */}
      <Show when={isItself(v()) && v().backAt}>
        {(at) => (
          <Dated words={atOrOn('It was there again at', at())} at={at()} style={hourOf(at())} testTag="back-at" />
        )}
      </Show>
      <Text tone="secondary" visible={!!factsOf(v(), now())} testTag="facts">
        {factsOf(v(), now())}
      </Text>
      <For each={all() ? v().doubts : v().doubts.slice(0, FEW)}>
        {(d) => (
          <Text role="small" tone="secondary" testTag="doubt">
            {d.text}
          </Text>
        )}
      </For>
      <Text role="smallStrong" visible={more() > 0 && !all()} onPress={() => setAll(true)} testTag="doubts-more">
        {`and ${more()} more`}
      </Text>
      <Show when={over()}>
        <Show when={v().nextLook} fallback={<Small testTag="next-look">It isn’t looked at any more.</Small>}>
          {(at) => (
            <Dated
              testTag="next-look"
              words={atOrOn(at() > now() ? 'Looked at again at' : 'It was to be looked at again at', at())}
              at={at()}
              style={hourOf(at())}
            />
          )}
        </Show>
      </Show>
    </Column>
  )
}
const FEW = 3

/** To an agent once more, with all that went on since: where the person may. */
export function Again(props: {
  of: Hand
  given: Moment | null
  env: Env
  world: World
  kind?: 'primary' | 'outline'
  small?: boolean
  weight?: number
  testTag?: string
}) {
  const h = () => props.of
  const problem = (g: Moment): Problem => ({
    from: g.from,
    // It went on since: what is handed over again is all of it.
    to: Math.max(g.to, Math.min(now(), g.from + 24 * HOUR)),
    says: h().title,
    deployment: props.env.current?.id ?? null,
    worker: g.worker,
  })
  return (
    <Show when={h().mine && props.world.canHand() && props.given}>
      {(g) => (
        <HandButton
          env={props.env}
          world={props.world}
          problem={() => problem(g())}
          gets={() => []}
          testTag={props.testTag}
          kind={props.kind ?? (onlyReads(h()) ? 'primary' : 'outline')}
          small={props.small}
          weight={props.weight}
          label={onlyReads(h()) ? 'Have it fixed' : 'Give it to an agent again'}
        />
      )}
    </Show>
  )
}

/** A stretch of the clock as a bar at its own place: how much of it is gone, and what is left. */
export function Stretch(props: { span: Span; from: number; to: number; done: number; tone: Tone; label: string }) {
  const at = () => placeIn(props.span, props.from, props.to)
  const none = 0.0001
  return (
    <Row width={-1} height={6} testTag="stretch">
      {along([
        <Spacer weight={Math.max(none, at().before)} />,
        <Meter
          weight={at().wide}
          thickness={6}
          max={1}
          values={[Math.min(1, Math.max(0, props.done))]}
          tones={[props.tone]}
          a11yLabel={props.label}
        />,
        <Spacer weight={Math.max(none, 1 - at().before - at().wide)} />,
      ])}
    </Row>
  )
}
export const toneOfVerify = (v: Verify): Tone =>
  v.state === 'came_back' ? 'danger' : v.state === 'verifying' ? 'secondary' : 'muted'
