import {
  Avatar,
  Blocks,
  Button,
  Card,
  Chart,
  Chip,
  Column,
  createSignal,
  For,
  type Hue,
  Icon,
  iii,
  type JSX,
  Page,
  Pin,
  Road,
  Row,
  Scroll,
  Sentence,
  Show,
  Text,
  Timestamp,
  usePage,
} from '@iii-dev/native-ui'
import {
  BURNUP,
  blocksOf,
  dateOf,
  dayOf,
  type Health,
  isDone,
  lateOf,
  type Milestone,
  type Project,
  WAITING,
  type Waiting,
  WHO,
  wordsOf,
} from './acme'

const MINUTE = 60_000

/**
 * The moment the page is about: the `now` its params carry, so a host that
 * fixes its clock (a screenshot test) can say which, else the script's.
 */
export function useNow(): number {
  const { now } = usePage().params
  return typeof now === 'number' ? now : Date.now()
}

export function Section(props: { title: string; children: JSX.Element }) {
  return (
    <Column gap={8}>
      <Text role="micro" tone="muted">
        {props.title}
      </Text>
      {props.children}
    </Column>
  )
}

/** A page that scrolls, with the last thing its pieces said on top when `last` is given. */
export function Sheet(props: { title: string; last?: string; tag?: string; children: JSX.Element }) {
  return (
    <Page title={props.title}>
      <Scroll weight={1}>
        <Column gap={20} padding={16}>
          <Text testTag={`${props.tag}-last`} role="code" tone="secondary" visible={props.last !== undefined}>
            {props.last}
          </Text>
          {props.children}
        </Column>
      </Scroll>
    </Page>
  )
}

/** Chips that do something each time they are pressed, `<tag>-<id>`. */
export function Acts(props: { tag: string; acts: readonly (readonly [id: string, text: string, act: () => void])[] }) {
  return (
    <Row gap={8} wrap>
      <For each={props.acts}>
        {([id, text, act]) => (
          <Chip testTag={`${props.tag}-${id}`} onPress={act}>
            {text}
          </Chip>
        )}
      </For>
    </Row>
  )
}

/** The square of a project: its colour, beside its name. */
export function Square(props: { hue: Hue; label: string; size?: number }) {
  return <Blocks label={props.label} size="square" side={props.size ?? 10} hue={props.hue} items={[{}]} />
}

/** A tile's name, and a few words after it. */
export function Title(props: { children: string; note?: string }) {
  return (
    <Row gap={7}>
      <Text role="smallStrong">{props.children}</Text>
      <Text role="small" tone="muted" visible={props.note !== undefined}>
        {props.note}
      </Text>
    </Row>
  )
}

export function How(props: { health: Health }) {
  return (
    <Row gap={6}>
      <Icon name={props.health.icon} size={14} tone={props.health.tone} />
      <Text role="small" tone={props.health.tone} maxLines={1}>
        {props.health.text}
      </Text>
    </Row>
  )
}

/** How long ago, in a mono too small to pull the eye. */
export function Ago(props: { minutes: number }) {
  const now = useNow()
  return <Timestamp at={now - props.minutes * MINUTE} style="short" role="codeSmall" tone="muted" />
}

export function Person(props: { who: string; size: number }) {
  const who = () => WHO[props.who]
  return <Avatar name={who().name} icon={who().icon} hue={who().hue} size={props.size} shape="circle" />
}

/** The question that waits, with its answers one tap away: the one card that stands out. */
export function Question(props: { waiting: Waiting }) {
  const [answer, setAnswer] = createSignal<string | null>(null)
  const w = () => props.waiting
  const send = (option: string) => {
    setAnswer(option)
    void iii.call('catalog8::answer', { ticket: w().key, answer: option }).catch(() => setAnswer(null))
  }
  return (
    <Card testTag={`ask-${w().key}`} tone={answer() ? 'default' : 'attention'} gap={8}>
      <Row gap={7}>
        <Square hue={w().project.hue} label={w().project.name} />
        <Text role="small" tone="secondary" weight={1} maxLines={1}>
          {answer() ? `You said ${answer()}` : w().by}
        </Text>
        <Ago minutes={w().since} />
      </Row>
      <Text role="strong">{w().title}</Text>
      <Row gap={6} visible={!answer()}>
        <For each={w().options ?? []}>
          {(option, i) => (
            <Button
              testTag={`answer-${option.split(' ')[0]}`}
              weight={1}
              small
              kind={i() === 1 ? 'primary' : 'soft'}
              onPress={() => send(option)}
            >
              {option}
            </Button>
          )}
        </For>
      </Row>
    </Card>
  )
}

/** Another thing that waits: what it is, and the one thing to do about it. */
export function Wait(props: { waiting: Waiting; act?: boolean }) {
  const w = () => props.waiting
  return (
    <Card gap={6} weight={1} height={-1}>
      <Row gap={7}>
        <Square hue={w().project.hue} label={w().project.name} />
        <Text role="small" tone="secondary" weight={1} maxLines={1}>
          {w().by}
        </Text>
        <Ago minutes={w().since} />
      </Row>
      <Text maxLines={2}>{w().title}</Text>
      <Show when={props.act}>
        <Row>
          <Button small kind="soft">
            {w().act}
          </Button>
        </Row>
      </Show>
    </Card>
  )
}

export const [FIRST, ...REST] = WAITING

/** A milestone: a block for each ticket, and under them where it is between its start and the day it lands. */
export function MilestoneCard(props: {
  milestone: Milestone
  hue: Hue
  side?: number
  words?: boolean
  picked?: string | null
  onPick?: (ticket: string) => void
}) {
  const now = useNow()
  const m = () => props.milestone
  const late = () => m().lands > m().due
  return (
    <Card testTag={`ms-${m().id}`} gap={10}>
      <Row gap={10}>
        <Pin n={m().n} hue={props.hue} />
        <Text role="strong" weight={props.side ? undefined : 1} maxLines={1}>
          {m().name}
        </Text>
        <Text role="small" tone="muted" weight={1} maxLines={1} visible={!!props.side}>
          {`${m().done} of ${m().all}`}
        </Text>
        <How
          health={{
            text: wordsOf(now, m()),
            tone: late() ? 'attention' : 'success',
            icon: late() ? 'triangle-alert' : 'circle-check',
          }}
        />
      </Row>
      <Blocks
        testTag={`blocks-${m().id}`}
        label={`${m().name}, ${m().done} of ${m().all} done`}
        size={props.side ? 'square' : 'line'}
        side={props.side}
        hue={props.hue}
        items={blocksOf(m())}
        selected={props.picked}
        onSelect={props.onPick}
      />
      <Show when={!isDone(m())}>
        <Road
          testTag={`road-${m().id}`}
          label={`Due ${dateOf(dayOf(now, m().due))}, lands ${dateOf(dayOf(now, m().lands))}, ${lateOf(m().lands - m().due)}`}
          hue={props.hue}
          from={dayOf(now, m().from)}
          due={dayOf(now, m().due)}
          lands={dayOf(now, m().lands)}
          words={{
            ...(props.words && { now: 'Today' }),
            due: `Due ${dateOf(dayOf(now, m().due))}`,
            lands: `Lands ${dateOf(dayOf(now, m().lands))}`,
          }}
        />
      </Show>
    </Card>
  )
}

interface Pace {
  agents: number
  lands: number
  ahead: number[]
  low: number[]
  high: number[]
}

/** How many agents work, in the person's hand, and what that comes to: until the worker has said it, the 4 there are. */
export function usePace() {
  const [paces, setPaces] = createSignal<Pace[]>([])
  const [agents, setAgents] = createSignal(4)
  iii.call<Pace[]>('catalog8::paces', {}).then(setPaces, () => {})
  const pace = () => paces().find((p) => p.agents === agents())
  return { agents, setAgents, most: () => paces().length || 6, pace, lands: () => pace()?.lands ?? 25 }
}
type Pacing = ReturnType<typeof usePace>

/** With 4 agents it lands on Jan 9, 4 days late. */
export function Say(props: { pacing: Pacing; project: Project; tag?: string }) {
  const now = useNow()
  const { agents, setAgents, most, lands } = props.pacing
  const off = () => lands() - 21
  return (
    <Sentence
      testTag={props.tag ?? 'say'}
      role="strong"
      parts={[
        'With',
        {
          id: 'agents',
          text: agents() === 1 ? '1 agent' : `${agents()} agents`,
          label: 'Agents at work',
          step: true,
          min: agents() <= 1,
          max: agents() >= most(),
        },
        'it lands on',
        { text: dateOf(dayOf(now, lands())) },
        ',',
        { text: lateOf(off()), tone: off() > 0 ? 'attention' : 'success' },
        '.',
      ]}
      onChange={(_, by) => setAgents((n) => n + by)}
    />
  )
}

/** Every 4 days since November: all the tickets and the ones done, the way ahead at this pace, and how sure it is. */
export function Landing(props: { pacing: Pacing; height: number; tag?: string }) {
  const now = useNow()
  const { pace, lands } = props.pacing
  /** The point of a day: the last one done is today. */
  const at = (days: number) => BURNUP.done.length - 1 + days / 4
  const late = () => lands() > 21
  return (
    <Chart
      testTag={props.tag ?? 'landing'}
      a11yLabel={`24 of 44 done, lands ${dateOf(dayOf(now, lands()))}`}
      kind="area"
      height={props.height}
      series={[BURNUP.all, BURNUP.done]}
      hues={['none', 'blue']}
      tones={['secondary', null]}
      min={0}
      ahead={[Array(9).fill(44), pace()?.ahead ?? Array(9).fill(null)]}
      cone={pace() && { series: 1, low: pace()?.low ?? [], high: pace()?.high ?? [] }}
      endLabels={['44 in all', '24 done']}
      marks={[
        { x: at(21), series: 0, kind: 'due' },
        {
          x: at(lands()),
          series: 0,
          kind: 'lands',
          tone: late() ? 'attention' : 'success',
          label: dateOf(dayOf(now, lands())),
        },
      ]}
      axes
      yLabels={false}
      ticks={[
        { x: 1.5, label: 'Nov' },
        { x: 8.5, label: 'Dec' },
        { x: 16, label: 'Jan' },
      ]}
      labels={Array.from({ length: 21 }, (_, i) => dateOf(dayOf(now, (i - 11) * 4)))}
    />
  )
}
