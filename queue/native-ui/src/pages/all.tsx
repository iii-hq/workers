/** Every queue: the one that waits longest above, or the one that was tapped, and the others in a list. */

import {
  Badge,
  Button,
  Card,
  Chart,
  Column,
  createSignal,
  Divider,
  EmptyState,
  For,
  Icon,
  IconButton,
  iii,
  ListRow,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { Insiders } from '../insiders'
import { queuesLine, troubled } from '../many'
import type { Queue } from '../model/api'
import { clearText, isHeld, lineText, missedText, moveText, paceOf, scaleOf, waitOf, waits } from '../model/pace'
import { count, grouped, MINUTE, spanText } from '../model/time'
import { momentText, PaceChart } from '../parts'
import { clock, deadCount, everyQueue, hueOfQueue, now, overview, pinned, queueOf, queues } from '../store'
import { Figure, figureSize, footOf, Inset, SIDE, Stale, untold, Waiting } from '../ui'
import { NoneButInsiders } from './needs'

/** The queue where one sent now waits longest; the first of them when none does, one that somebody made if there is. */
export function longest(): Queue | undefined {
  const all = [...queues()].sort((a, b) => Number(!!a.keeper) - Number(!!b.keeper))
  let [best, most] = [all[0], -1]
  for (const q of all) {
    const stands = q.waiting && waitOf(q) === null && waits(q, now())
    const wait = stands ? Number.POSITIVE_INFINITY : (waitOf(q) ?? 0)
    if (wait > most) [best, most] = [q, wait]
  }
  return best
}

/** `9` and `min`: a wait as one big number. */
export function bigWait(q: Queue): { value: string; unit: string } {
  const wait = waitOf(q)
  if (q.waiting === null) return { value: '–', unit: '' }
  if (isHeld(q)) return { value: grouped(q.running ?? 0), unit: q.running === 1 ? 'runs' : 'run' }
  if (wait === null) return { value: grouped(q.waiting), unit: q.waiting === 1 ? 'waits' : 'wait' }
  if (wait < MINUTE)
    return wait < 1000 ? { value: 'none', unit: '' } : { value: String(Math.round(wait / 1000)), unit: 's' }
  const minutes = Math.round(wait / MINUTE)
  return minutes < 90 ? { value: String(minutes), unit: 'min' } : { value: String(Math.round(minutes / 60)), unit: 'h' }
}

export function AllPage() {
  const [picked, setPicked] = createSignal<string | null>(null)
  const [finding, setFinding] = createSignal(false)
  const [text, setText] = createSignal('')
  const [moment, setMoment] = createSignal<number | null>(null)
  const top = () => queueOf(picked()) ?? queueOf(pinned()) ?? longest()
  const words = () => text().trim().toLowerCase()
  const others = () =>
    words()
      ? everyQueue().filter((q) => q.name.toLowerCase().includes(words()))
      : queues().filter((q) => q.name !== top()?.name)
  const dead = () => troubled().reduce((n, q) => n + deadCount(q), 0)
  const most = () => troubled()[troubled().length - 1]
  const pick = (name: string) => {
    setPicked(name)
    setMoment(null)
  }
  return (
    <Page
      title="All queues"
      subtitle={queuesLine()}
      actions={
        <IconButton
          testTag="search"
          icon={finding() ? 'x' : 'search'}
          label={finding() ? 'Close the search' : 'Find a queue'}
          visible={queues().length > 0}
          onPress={() => {
            setText('')
            setFinding(!finding())
          }}
        />
      }
    >
      <Show when={overview()} fallback={<Waiting />}>
        <Show when={top()} fallback={<NoneButInsiders />}>
          {(q) => (
            <Scroll testTag="all" gap={16} padding={[16, 0, 32, 0]}>
              <Inset>
                <Stale />
                <Show when={finding()}>
                  <TextField
                    testTag="search-field"
                    autofocus
                    clearable
                    autocorrect={false}
                    leadingIcon="search"
                    placeholder="Find a queue"
                    value={text()}
                    onChange={setText}
                  />
                </Show>
                <Show when={dead() > 0 && !words()}>
                  <Card
                    tone="danger"
                    testTag="alert"
                    onPress={() =>
                      troubled().length === 1
                        ? void iii.nav.push('gave-up', { queue: most().name })
                        : iii.nav.popToRoot()
                    }
                  >
                    <Row gap={12} align="center">
                      <Icon name="circle-alert" size={18} tone="danger" />
                      <Text weight={1} maxLines={2}>
                        {`${count(dead(), 'message')} gave up, ${troubled().length === 1 ? `in ${most().name}` : `${grouped(deadCount(most()))} in ${most().name}`}`}
                      </Text>
                      <Icon name="chevron-right" size={16} tone="muted" />
                    </Row>
                  </Card>
                </Show>
                <Show when={!words()}>
                  <Top queue={q()} longest={longest()?.name === q().name} moment={moment()} onMoment={setMoment} />
                </Show>
              </Inset>
              <Column>
                <Row gap={12} padding={[4, SIDE]}>
                  <Text role="micro" tone="muted" weight={1} testTag="others-title">
                    {words() ? `${others().length} FOUND` : others().length ? `THE OTHER ${others().length}` : ''}
                  </Text>
                  <Text role="small" tone="muted" visible={!words() && others().length > 0}>
                    {others().some((o) => waits(o, now())) ? 'tap to see it above' : 'none of them waits'}
                  </Text>
                </Row>
                <For each={others()}>
                  {(o) => (
                    <>
                      <ListRow
                        testTag={`queue-${o.name}`}
                        hue={hueOfQueue(o.name)}
                        title={o.name}
                        subtitle={o.waiting === null ? (untold(o) ?? '') : moveText(o, now())}
                        onPress={() => (words() ? void iii.nav.push('queue', { queue: o.name }) : pick(o.name))}
                        trailing={
                          <Show when={deadCount(o) > 0} fallback={<Spark queue={o} />}>
                            <Badge variant="alert">{`${grouped(deadCount(o))} gave up`}</Badge>
                          </Show>
                        }
                      />
                      <Divider />
                    </>
                  )}
                </For>
                <Show when={words() && !others().length}>
                  <EmptyState
                    testTag="none-found"
                    icon="search"
                    title={`No queue called ${text().trim()}`}
                    description={`There ${everyQueue().length === 1 ? 'is 1' : `are ${everyQueue().length}`} on this engine.`}
                  />
                </Show>
              </Column>
              <Show when={!words()}>
                <Insiders onPick={pick} />
              </Show>
            </Scroll>
          )}
        </Show>
      </Show>
    </Page>
  )
}

/** `9` as large as can be, `1,204` with room for what stands beside it. */
const BIG = [
  [2, 68],
  [3, 56],
  [5, 44],
] as const

function Top(props: { queue: Queue; longest: boolean; moment: number | null; onMoment: (at: number | null) => void }) {
  const q = () => props.queue
  const wait = () => bigWait(q())
  const size = () => figureSize(wait().value, BIG)
  const pace = () => paceOf(q())
  const under = () => [lineText(q(), now()).split(', ')[0], clearText(q(), clock(), now())].filter(Boolean).join(' · ')
  return (
    <Column gap={12} testTag="top">
      <Row gap={12} align="center">
        <Text role="micro" tone="muted" weight={1} testTag="top-title">
          {props.longest && waitOf(q()) !== 0 ? 'LONGEST WAIT NOW' : `WAIT NOW, ${q().name.toUpperCase()}`}
        </Text>
        <Text role="codeSmall" tone="muted" visible={!!pace()} testTag="top-aside">
          {(props.moment !== null && momentText(q(), props.moment)) || `last ${spanText(pace()?.span ?? 0)}`}
        </Text>
      </Row>
      <Row gap={8} align="end">
        <Figure testTag="top-wait" text={wait().value} fits={BIG} />
        <Text role="heading" visible={!!wait().unit} padding={[0, 0, footOf(size(), 5), 0]}>
          {wait().unit}
        </Text>
        <Text role="small" tone="muted" weight={1} align="end" padding={[0, 0, footOf(size(), 4), 0]}>
          {q().unheard
            ? 'and nobody listens'
            : isHeld(q())
              ? 'and none is done'
              : missedText(q())
                ? `and ${missedText(q())}`
                : waitOf(q()) === null
                  ? 'and nothing says how long'
                  : 'until one sent now is handled'}
        </Text>
      </Row>
      <Text tone="muted" visible={!!untold(q())}>
        {untold(q()) ?? ''}
      </Text>
      <Show when={pace()}>
        <PaceChart
          queue={q()}
          height={140}
          legend
          moment={props.moment}
          onMoment={props.onMoment}
          testTag="top-chart"
        />
      </Show>
      <Row gap={8} align="center">
        <Column weight={1}>
          <Text role="large" maxLines={1} testTag="top-name">
            {q().name}
          </Text>
          <Text role="small" tone="muted" maxLines={1}>
            {under()}
          </Text>
        </Column>
        <IconButton
          testTag="top-rules"
          icon="sliders-horizontal"
          label="Change the rules"
          visible={!!q().rules}
          onPress={() => void iii.nav.push('rules', { queue: q().name })}
        />
        <Button testTag="top-open" kind="primary" onPress={() => void iii.nav.push('queue', { queue: q().name })}>
          Open
        </Button>
      </Row>
    </Column>
  )
}

/** What it did in the last minutes, small. */
export function Spark(props: { queue: Queue; width?: number; bars?: number; series?: number[]; top?: number }) {
  const done = () => props.series ?? props.queue.recent?.done.slice(-(props.bars ?? 18)) ?? []
  // A burst is cut here too, in amber.
  const top = () => props.top ?? (props.series ? Math.max(0, ...props.series) : scaleOf([props.queue]).down)
  return (
    <Chart
      kind="bar"
      visible={done().some((n) => n > 0)}
      width={props.width ?? 84}
      height={26}
      max={Math.max(1, top())}
      series={done()}
      zeros
      hues={[hueOfQueue(props.queue.name)]}
      tones={done().map((n) => (n > top() ? 'attention' : null))}
    />
  )
}
