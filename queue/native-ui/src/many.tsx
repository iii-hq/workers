/** A queue where many gave up: how they are spread, and what settles most of them. And what is said of all queues. */

import { Button, Column, iii, Meter, Row, Show, Text } from '@iii-dev/native-ui'
import { putBackAll, throwAway, wentOf } from './actions'
import { useAim } from './aim'
import type { Queue } from './model/api'
import { expiredKind, isExpired } from './model/letters'
import { lineText, type Move, moveOf, sentText, unheardText } from './model/pace'
import { count, grouped, listText, plural } from './model/time'
import {
  allRead,
  clock,
  deadCount,
  deadKnown,
  isActing,
  isPart,
  lettersOf,
  now,
  overview,
  queues,
  readingOf,
} from './store'
import { type Ask, SIDE, transportName } from './ui'

/** The queues where some gave up, the quickest to settle first. */
export const troubled = (): Queue[] =>
  queues()
    .filter((q) => deadCount(q) > 0)
    .sort((a, b) => deadCount(a) - deadCount(b) || (a.name < b.name ? -1 : 1))

const doing = (...moves: Move[]): Queue[] => queues().filter((q) => moves.includes(moveOf(q, now())))

/** The queues whose line doesn't move, in a sentence each kind; null when all do, or nothing tells. */
export function stuckText(): string | null {
  const still = doing('stopped')
  const held = doing('held')
  const unheard = doing('unheard').filter((q) => q.waiting)
  const said = [
    still.length ? `${listText(still.map((q) => q.name))} ${plural(still.length, 'stands', 'stand')} still.` : '',
    ...held.map((q) => `In ${q.name}, ${lineText(q, now())}.`),
    unheard.length ? `Nobody listens to ${listText(unheard.map((q) => q.name))} now.` : '',
  ].filter(Boolean)
  return said.length ? said.join(' ') : null
}

const theQueues = (n: number): string => (n === 1 ? 'the queue' : `the ${n} queues`)

/** What the queues that need nobody do, as far as it is known: `All 7 queues are moving.` */
export function calmText(): string {
  const all = queues()
  const hushed = doing('unknown').length
  if (hushed === all.length) return `${transportName()} doesn’t say what waits in ${theQueues(all.length)}.`
  const but = hushed
    ? ` ${transportName()} doesn’t say how ${hushed === 1 ? 'the other one does' : `the other ${hushed} do`}.`
    : ''
  const known = all.length - hushed
  // Nothing says how fast these go: only what waits.
  const untimed = doing('untimed', 'counting').length
  if (untimed) {
    const waiting = all.reduce((n, q) => n + (q.waiting ?? 0), 0)
    const some = all.filter((q) => q.waiting).map((q) => q.name)
    return `${waiting ? `${count(waiting, 'message')} ${plural(waiting, 'waits', 'wait')} in ${listText(some)}` : `Nothing waits in ${theQueues(known)}`}.${but}`
  }
  const quiet = doing('quiet').length
  const moving = known - quiet
  const who = (n: number) =>
    known === 1
      ? 'The queue is'
      : n === known
        ? `All ${known} queues are`
        : `${count(n, 'queue')} ${plural(n, 'is', 'are')}`
  return `${moving ? `${who(moving)} moving` : `${who(quiet)} quiet`}.${but}`
}

/** The page in a sentence, what matters between `*`. */
export function headline(): string {
  const all = queues()
  const dead = troubled()
  const stands = stuckText()
  const total = dead.reduce((n, q) => n + deadCount(q), 0)
  if (total) {
    const others = all.filter((q) => !dead.includes(q)).map((q) => moveOf(q, now()))
    const rest = stands
      ? stands
      : others.includes('unknown')
        ? `${transportName()} doesn’t say how the rest does.`
        : others.some((move) => move !== 'quiet' && move !== 'untimed' && move !== 'counting')
          ? 'The rest is moving.'
          : ''
    return `*${count(total, 'message')} gave up* in ${count(dead.length, 'queue')}. ${rest}`.trim()
  }
  const told = all.every(deadKnown)
  if (stands) return `*${stands}*${told ? ' Nothing gave up.' : ''}`
  return told
    ? `*Nothing needs you.* ${calmText()}`
    : `*${transportName()} doesn’t say what gave up*${all.some(deadKnown) ? ` in ${listText(all.filter((q) => !deadKnown(q)).map((q) => q.name))}` : ''}. ${calmText()}`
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
  const part = isPart(q) ? ` These are the first ${letters.length}.` : ''
  const alone = q.unheard ? ` ${unheardText(q)}` : ''
  return `${sentText(letters, clock(), now())}${expired}${part}${alone}`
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
  const aim = useAim(
    () => lettersOf(name()),
    () => [name()],
  )
  const free = () => iii.env.online && !isActing(name())
  const throwAll = () => {
    const { letters, came } = aim()
    void throwAway(name(), letters, { came })
  }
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
            enabled={free() && lettersOf(name()).length > 0}
            onPress={throwAll}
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
          enabled={free()}
          onPress={() =>
            allRead(props.queue)
              ? props.ask({ queue: name(), ...aim() })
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
