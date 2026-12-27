/**
 * Keeps a problem quiet, as a sentence (N16): until it happens some more
 * times, until a new version, or for good, with what that means drawn under
 * it. The same page changes a silence that stands.
 */

import {
  type Accessor,
  Button,
  Card,
  Chip,
  Column,
  createMemo,
  createSignal,
  Divider,
  For,
  Icon,
  iii,
  type JsonObject,
  ListRow,
  Page,
  Row,
  Scroll,
  Sentence,
  type SentencePart,
  Show,
  StatusDot,
  Text,
  Timeline,
  usePage,
} from '@iii-dev/native-ui'
import { silence, undo } from '../actions'
import type { Problem, Rule } from '../model/api'
import { dailyOf, isGoing, paceText, waitOf } from '../model/hours'
import type { Card as ProblemCard } from '../model/problems'
import { clockTime, DAY, daysAway, HOUR } from '../model/time'
import { aboutText, dayName, sameRule, UNREAD, upper } from '../model/words'
import { clock, done, hueOf, isActing, now, sameClock } from '../store'
import { Section } from '../ui'
import { Missing, useSubject } from './problem'

const QUICK = [5, 10, 20, 50]
const MOST = 1000
/** Marks drawn of what is still to come. */
const AHEAD = 120

export function SilencePage(props: { params: JsonObject }) {
  const subject = useSubject(() => String(props.params.id ?? ''))
  const it = subject.card
  return (
    <Page
      testTag="silence-page"
      title={it()?.problem.status === 'ignored' ? 'Change its silence' : 'Silence it'}
      subtitle={it() ? `${it()?.problem.title}, in ${it()?.problem.worker}` : null}
    >
      <Show when={it()} fallback={<Missing subject={subject} />}>
        {(c: Accessor<ProblemCard>) => <Editor card={c()} hours={subject.hours()} />}
      </Show>
    </Page>
  )
}

function Editor(props: { card: ProblemCard; hours: ReturnType<ReturnType<typeof useSubject>['hours']> }) {
  const page = usePage()
  const p = (): Problem => props.card.problem
  // What stands when the page opens: the sentence begins at it.
  const before = p().status === 'ignored' ? p().rule : null
  const wait = createMemo(() => waitOf(p(), props.card.stretch, now()))
  const [kind, setKind] = createSignal<Rule['kind']>(before?.kind ?? 'occurrences')
  const [n, setN] = createSignal(before?.kind === 'occurrences' ? before.count : (wait() ?? 0) > 6 * HOUR ? 5 : 50)
  const [slot, setSlot] = createSignal<string | null>(kind() === 'occurrences' ? 'count' : 'rule')
  const busy = () => isActing(p().id)
  const [saved, setSaved] = createSignal(false)
  const rule = (): Rule =>
    kind() === 'occurrences' ? { kind: 'occurrences', count: n() } : { kind: kind() as 'forever' | 'version_change' }
  const change = (act: () => void) => {
    act()
    setSaved(false)
  }
  const kinds = (): [Rule['kind'], string][] => [
    ['occurrences', 'It happens'],
    // Without a version there is nothing a new one would differ from.
    ...(p().version ? ([['version_change', 'New version']] as [Rule['kind'], string][]) : []),
    ['forever', 'For good'],
  ]
  const parts = (): SentencePart[] => {
    if (kind() === 'forever') return ['Keep quiet', { id: 'rule', text: 'for good', label: 'until when' }]
    if (kind() === 'version_change') {
      return ['Keep quiet until', { id: 'rule', text: 'a new version', label: 'until when' }, `of ${p().worker} runs`]
    }
    return [
      'Keep quiet until',
      { id: 'rule', text: 'it happens', label: 'until when' },
      { id: 'count', text: `${n()} more ${n() === 1 ? 'time' : 'times'}`, label: 'how many times' },
    ]
  }
  /** When it is heard again at this pace; null when nobody can tell. */
  const ends = () => {
    const w = wait()
    return kind() !== 'occurrences' || w === null ? null : Math.max(now(), p().last + n() * w)
  }
  const means = () => {
    if (props.card.ignored) return upper(UNREAD)
    if (kind() === 'forever') return 'You don’t hear it again, unless you ask to'
    if (kind() === 'version_change') return `You hear it again after ${p().version}`
    const at = ends()
    if (at === null) return `You hear it again after ${n()} more`
    const days = daysAway(clock(), at, now())
    if (days === 0) return `You hear it again today, near ${clockTime(clock(), at).slice(0, 5)}`
    if (days < 60) return `You hear it again ${days === 1 ? 'tomorrow' : `on ${dayName(clock(), at, now())}`}`
    return `You hear it again in ${aboutText(at - now()).toLowerCase()}`
  }
  const pace = () => {
    if (isGoing(props.card.stretch, now())) return paceText(props.card.stretch)
    const daily = dailyOf(props.hours, clock(), now())
    return daily && `${daily} until now`
  }
  const save = async () => {
    if (!(await silence(p(), rule()))) return
    setSaved(true)
    setSlot(null)
  }
  const back = async () => {
    if (await undo(done().find((d) => d.id === p().id)?.ids ?? [p().id])) setSaved(false)
  }
  const unchanged = () => !!before && sameRule(before, rule()) && !saved()
  return (
    <>
      <Scroll weight={1}>
        <Column gap={24} padding={[16, 0, 32, 0]}>
          <Column gap={12} padding={[0, 16]}>
            <Sentence
              testTag="sentence"
              role="display"
              parts={parts()}
              active={slot()}
              onSelect={(id: string) => setSlot(slot() === id ? null : id)}
            />
            <Show when={slot() === 'rule'}>
              <Card testTag="rules">
                <Row gap={8} wrap>
                  <For each={kinds()}>
                    {([k, label]) => (
                      <Chip testTag={`rule-${k}`} selected={kind() === k} onPress={() => change(() => setKind(k))}>
                        {label}
                      </Chip>
                    )}
                  </For>
                </Row>
              </Card>
            </Show>
            <Show when={slot() === 'count' && kind() === 'occurrences'}>
              <Card testTag="counts" gap={12}>
                <Row align="center" justify="spaceBetween">
                  <Button
                    testTag="less"
                    kind="outline"
                    icon="minus"
                    a11yLabel="One less"
                    enabled={n() > 1}
                    onPress={() => change(() => setN(n() - 1))}
                  />
                  <Text role="title" testTag="count">
                    {String(n())}
                  </Text>
                  <Button
                    testTag="more"
                    kind="outline"
                    icon="plus"
                    a11yLabel="One more"
                    enabled={n() < MOST}
                    onPress={() => change(() => setN(n() + 1))}
                  />
                </Row>
                <Row gap={8}>
                  <For each={QUICK}>
                    {(q) => (
                      <Chip testTag={`count-${q}`} selected={n() === q} onPress={() => change(() => setN(q))}>
                        {String(q)}
                      </Chip>
                    )}
                  </For>
                </Row>
              </Card>
            </Show>
          </Column>
          <Section testTag="means" title="WHAT THAT MEANS" aside={props.card.ignored ? null : pace()}>
            <Text role="strong">{means()}</Text>
            <Show when={!props.card.ignored}>
              <Ahead card={props.card} times={props.hours.times} wait={wait()} ends={ends()} quiet={kind()} />
            </Show>
          </Section>
          <Section title="MEANWHILE" rows>
            <Column>
              <Show when={!props.card.ignored}>
                <ListRow icon="hash" title="Each one is still counted" subtitle="You see the count under Silenced" />
              </Show>
              <ListRow
                icon="archive"
                title="Only the last one is kept in full"
                subtitle="Of the others, what they said and when"
              />
              <Show when={before}>
                <ListRow
                  icon="history"
                  title="It counts from now"
                  subtitle="What happened under the silence it has does not count in the new one"
                />
              </Show>
            </Column>
          </Section>
        </Column>
      </Scroll>
      <Divider />
      <Show
        when={saved()}
        fallback={
          <Row padding={[10, 16]}>
            <Button
              testTag="save"
              kind="primary"
              weight={1}
              loading={busy()}
              enabled={iii.env.online && !unchanged()}
              onPress={() => void save()}
            >
              {before ? 'Change it' : 'Silence it'}
            </Button>
          </Row>
        }
      >
        <Row gap={12} padding={[10, 16]} align="center" testTag="saved">
          <Icon name="circle-check" size={18} />
          <Text role="strong" weight={1}>
            Silenced
          </Text>
          <Button testTag="saved-undo" kind="outline" loading={busy()} onPress={() => void back()}>
            Undo
          </Button>
          <Button testTag="saved-done" kind="primary" onPress={() => page.pop()}>
            Done
          </Button>
        </Row>
      </Show>
    </>
  )
}

/** What happened, what comes if it goes on like this, and how long it stays quiet. */
function Ahead(props: {
  card: ProblemCard
  times: readonly number[] | null
  wait: number | null
  ends: number | null
  quiet: Rule['kind']
}) {
  const range = createMemo(() => {
    const n = now()
    const wait = props.wait ?? DAY
    const ahead = Math.max((props.ends ?? n) - n + 2 * wait, wait < HOUR ? 4 * HOUR : 7 * DAY)
    // As much behind as ahead, and no more than there was.
    const behind = Math.min(ahead, Math.max(n - props.card.problem.first + wait / 2, ahead / 3))
    return { from: Math.round(n - behind), to: Math.round(n + ahead) }
  })
  const marks = createMemo(() => {
    const { from, to } = range()
    const past = (props.times ?? [props.card.problem.last]).filter((t) => t >= from).slice(-AHEAD)
    const next: number[] = []
    if (props.wait) {
      let at = props.card.problem.last + props.wait
      // One that fell quiet: the next is not in the past.
      while (at <= now()) at += props.wait
      for (; at <= to && next.length < AHEAD; at += props.wait) next.push(Math.round(at))
    }
    return [...past, ...next].map((at) => ({ at }))
  })
  const until = () => (props.quiet === 'occurrences' ? (props.ends ?? range().to) : range().to)
  return (
    <Column gap={10}>
      <Timeline
        testTag="ahead"
        from={range().from}
        to={range().to}
        now={sameClock()}
        nowLabel="now"
        zone={clock().timezone}
        labelWidth={0}
        tracks={[{ id: 'it', label: props.card.problem.worker, hue: hueOf(props.card.problem.worker), marks: marks() }]}
        highlights={[{ at: now(), for: Math.max(0, until() - now()), tone: 'muted', label: 'silent' }]}
      />
      <Row gap={16} wrap>
        <Row gap={6}>
          <StatusDot hue={hueOf(props.card.problem.worker)} />
          <Text role="small" tone="muted">
            happened
          </Text>
        </Row>
        <Row gap={6} visible={props.wait !== null}>
          <Icon name="circle" size={10} tone="muted" />
          <Text role="small" tone="muted">
            if it goes on like this
          </Text>
        </Row>
      </Row>
    </Column>
  )
}
