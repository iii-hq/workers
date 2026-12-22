/** A queue where many gave up: how they are spread, and what settles most of them. And what is said of all queues. */

import { Button, Column, iii, Meter, Row, Show, Text } from '@iii-dev/native-ui'
import { putBackAll, throwAway, wentOf } from './actions'
import type { Queue } from './model/api'
import { expiredKind, isExpired } from './model/letters'
import { moveOf, sentText } from './model/pace'
import { count, grouped, listText, plural } from './model/time'
import { allRead, clock, deadCount, isPart, lettersOf, MOST, now, overview, queues, readingOf } from './store'
import { type Ask, SIDE } from './ui'

/** The queues where some gave up, the quickest to settle first. */
export const troubled = (): Queue[] =>
  queues()
    .filter((q) => deadCount(q) > 0)
    .sort((a, b) => deadCount(a) - deadCount(b) || (a.name < b.name ? -1 : 1))

const stuck = (): Queue[] => queues().filter((q) => moveOf(q, now()) === 'stopped')

/** The page in a sentence, what matters between `*`. */
export function headline(): string {
  const all = queues()
  const dead = troubled()
  const still = stuck()
  const stands = still.length
    ? `${listText(still.map((q) => q.name))} ${plural(still.length, 'stands', 'stand')} still.`
    : null
  const total = dead.reduce((n, q) => n + deadCount(q), 0)
  if (total) {
    const rest = stands ?? (all.length > dead.length ? 'The rest is moving.' : '')
    return `*${count(total, 'message')} gave up* in ${count(dead.length, 'queue')}. ${rest}`.trim()
  }
  if (stands) return `*${stands}* Nothing gave up.`
  const moving = all.filter((q) => moveOf(q, now()) !== 'quiet').length
  if (!moving)
    return `*Nothing needs you.* ${all.length === 1 ? 'The queue is' : `All ${all.length} queues are`} quiet.`
  return `*Nothing needs you.* ${all.length === 1 ? 'The queue is' : moving === all.length ? `All ${all.length} queues are` : `${count(moving, 'queue')} ${plural(moving, 'is', 'are')}`} moving.`
}

/** What gave up in a queue with many, in words. */
export function manyText(q: Queue): string {
  const letters = lettersOf(q.name)
  const reading = readingOf(q.name)
  const total = deadCount(q)
  const went = wentOf(q.name)
  const gone = letters.filter((l) => isExpired(l, reading, now())).length
  const verb = total === 1 ? 'is' : 'are'
  if (went?.back && allRead(q)) {
    const left = gone === total ? `Only the ${total} that expired ${verb} left.` : `${grouped(total)} ${verb} left.`
    return `${grouped(went.back)} went back. ${left}`
  }
  const kind = expiredKind(letters, reading, now())
  const expired = !gone
    ? ''
    : gone === total
      ? ` All ${total} have expired.`
      : kind
        ? ` The ${gone} ${kind} ${plural(gone, 'one has', 'ones have')} expired.`
        : ` ${gone} ${plural(gone, 'has', 'have')} expired.`
  const part = isPart(q) ? ` These are the first ${MOST}.` : ''
  return `${sentText(letters, clock(), now())}${expired}${part}`
}

/** What most of them said as they gave up: `38 of 41 said:` and the words; null when no error was kept. */
export function mostSaid(queue: string): { who: string; said: string } | null {
  const { reasons, count: all } = readingOf(queue)
  const first = reasons[0]
  if (!first) return null
  const who =
    first.count === all
      ? all === 1
        ? 'It said'
        : all === 2
          ? 'Both said'
          : `All ${all} said`
      : `${first.count} of ${all} said`
  return { who, said: first.text }
}

/** Why they gave up, in the words of what they call. */
export function MostSaid(props: { queue: string; lines?: number; inset?: boolean }) {
  return (
    <Show when={mostSaid(props.queue)}>
      {(m) => (
        <Column gap={2} padding={props.inset ? [0, SIDE] : 0} testTag={`said-${props.queue}`}>
          <Text role="small" tone="muted">
            {`${m().who}`}
          </Text>
          <Text role="codeSmall" maxLines={props.lines ?? 2}>
            {m().said}
          </Text>
        </Column>
      )}
    </Show>
  )
}

/** The ones it makes sense to put back: not past their own deadline. */
export const usable = (q: Queue) => {
  const reading = readingOf(q.name)
  return lettersOf(q.name).filter((l) => !isExpired(l, reading, now()))
}

/** What to do about a queue with many: the button that settles most of it, and a look. */
export function ManyButtons(props: { queue: Queue; ask: (ask: Ask) => void; small?: boolean; look?: string }) {
  const name = () => props.queue.name
  const good = () => usable(props.queue)
  return (
    <Row gap={8}>
      <Show
        when={good().length > 0}
        fallback={
          <Button
            testTag={`throw-${name()}`}
            kind="destructive"
            small={props.small}
            weight={1}
            enabled={iii.env.online && lettersOf(name()).length > 0}
            onPress={() => void throwAway(name(), lettersOf(name()))}
          >
            {`Throw away ${lettersOf(name()).length}`}
          </Button>
        }
      >
        <Button
          testTag={`back-${name()}`}
          kind="primary"
          small={props.small}
          weight={1}
          enabled={iii.env.online}
          onPress={() =>
            allRead(props.queue)
              ? props.ask({ queue: name(), letters: lettersOf(name()) })
              : void putBackAll(name(), deadCount(props.queue))
          }
        >
          {`Put back ${grouped(allRead(props.queue) ? good().length : deadCount(props.queue))}`}
        </Button>
      </Show>
      <Button
        testTag={`look-${name()}`}
        kind="outline"
        small={props.small}
        onPress={() => void iii.nav.push('gave-up', { queue: name() })}
      >
        {props.look ?? 'Look first'}
      </Button>
    </Row>
  )
}

/** How the messages of a queue are spread, when a field tells them apart. */
export function Kinds(props: { queue: string; legend?: boolean }) {
  const kinds = () => readingOf(props.queue).kinds
  return (
    <Meter
      testTag={`kinds-${props.queue}`}
      visible={kinds().length > 1}
      values={kinds().map((k) => k.count)}
      hues={kinds().map((k) => k.hue)}
      labels={kinds().map((k) => k.value)}
      legend={props.legend ?? true}
    />
  )
}

export const queuesLine = (): string | undefined => {
  if (!overview()) return undefined
  const n = queues().length
  return n ? `${count(n, 'queue')} · ${iii.env.online ? 'live' : 'not connected'}` : undefined
}
