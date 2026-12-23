/** A queue where few gave up: try one, and if it works now, put back the rest. The card, the page and the widget say it alike. */

import { type Accessor, Button, createSignal, For, Icon, iii, Row, Show, Spinner, Text } from '@iii-dev/native-ui'
import { putBack, tryOne } from './actions'
import type { Aim } from './aim'
import type { Letter, Queue } from './model/api'
import { titleText } from './model/letters'
import { missedText, unheardText, waits, worksAgain } from './model/pace'
import { grouped, SECOND, whenText } from './model/time'
import {
  base,
  clock,
  deadCount,
  eachHere,
  isActing,
  lettersOf,
  now,
  readingOf,
  setTrial,
  type Trial,
  trialOf,
} from './store'

/** So few are named one by one. */
export const FEW = 5

export const isFew = (q: Queue): boolean => deadCount(q) <= FEW && eachHere(q)

export const isTrying = (t: Trial | undefined): boolean => t?.state === 'line' || t?.state === 'running'
/** It was handled: the worker counted it. */
export const worked = (t: Trial | undefined): boolean => t?.state === 'done'
/** There is nothing more to know of it: handled, or gone without a word. */
export const settled = (t: Trial | undefined): boolean => worked(t) || t?.state === 'gone'

/** The last failure among what gave up, or null when one does not say. */
function lastFailure(letters: readonly Letter[]): number | null {
  let last = 0
  for (const l of letters) {
    const at = l.failedAt ?? l.sentAt
    if (at === null) return null
    last = Math.max(last, at)
  }
  return last || null
}

/** `Since 12:38, 21 others went through, so it works again.`, or null. */
export function worksText(q: Queue): string | null {
  const works = worksAgain(q, lastFailure(lettersOf(q.name)), base())
  if (!works) return null
  const others = `${grouped(works.done)} ${works.done === 1 ? 'other' : 'others'}`
  return `Since ${whenText(clock(), works.since, now())}, ${others} went through, so it works again.`
}

/** `under 2 s`: what was looked at now and then is known to be no longer than that. */
export const tookText = (ms: number): string => `under ${Math.max(1, Math.ceil(ms / SECOND))} s`

/** What became of the one that was tried. */
export function trialText(q: Queue, t: Trial): string {
  const left = deadCount(q)
  if (q.unheard && t.state !== 'failed') return `${t.name} went back. ${unheardText(q)}`
  const others = left === 0 ? '' : left === 1 ? ' The other one can go.' : ` The other ${left} can go.`
  const here = left === 0 ? '' : left === 1 ? ' The other one is still here.' : ` The other ${left} are still here.`
  switch (t.state) {
    case 'line':
      return `${[`${t.name} is in line again`, missedText(q)].filter(Boolean).join(': ')}.`
    case 'running':
      return `${t.name} is on its way.`
    case 'again':
      return `${t.name} failed once more. It is tried again at ${whenText(clock(), t.nextAt ?? now(), now(), true)}.`
    case 'done':
      return `${t.name} was handled${t.took === null ? '' : ` in ${tookText(t.took)}`}.${others}`
    case 'failed':
      return `${t.name} gave up again.`
    default:
      return `${t.name} went back, and nothing here says what became of it.${here}`
  }
}

/** The names of what gave up, and of the one being tried. */
export function Names(props: { queue: Queue }) {
  const q = () => props.queue.name
  const trial = () => trialOf(q())
  return (
    <Row gap={20} wrap testTag={`names-${q()}`}>
      <Show when={trial() && trial()?.state !== 'failed'}>
        <Row gap={8} align="center">
          <Show when={settled(trial())} fallback={<Spinner width={18} height={18} testTag={`trying-${q()}`} />}>
            <Icon name={worked(trial()) ? 'circle-check' : 'corner-down-left'} size={20} />
          </Show>
          <Text maxLines={1}>{trial()?.name ?? ''}</Text>
        </Row>
      </Show>
      <For each={lettersOf(q())}>
        {(letter) => (
          <Row gap={8} align="center">
            <Icon name="circle-x" size={20} tone="danger" />
            <Text maxLines={1}>{titleText(letter, readingOf(q()))}</Text>
          </Row>
        )}
      </For>
    </Row>
  )
}

/** One goes ahead of the others only where it is handled soon. */
const canTry = (q: Queue): boolean =>
  lettersOf(q.name).length > 1 && !q.unheard && !waits(q, now()) && !settled(trialOf(q.name))

/** Which buttons a queue where few gave up has now. */
export const fewShape = (q: Queue): string =>
  canTry(q) || isTrying(trialOf(q.name)) ? 'try' : lettersOf(q.name).length === 1 ? 'one' : 'rest'

/** The buttons of a queue where few gave up. */
export function FewButtons(props: { queue: Queue; aim: Accessor<Aim>; small?: boolean; look?: () => void }) {
  const name = () => props.queue.name
  const letters = () => props.aim().letters
  const trial = () => trialOf(name())
  const [busy, setBusy] = createSignal(false)
  const free = () => iii.env.online && !isActing(name()) && props.aim().ready
  const trying = () => busy() || isTrying(trial())
  const first = async () => {
    const [letter] = letters()
    if (!letter || busy() || !free()) return
    setBusy(true)
    await tryOne(name(), letter)
    setBusy(false)
  }
  const rest = () => {
    if (!free()) return
    const [queue, { letters: left, came }] = [name(), props.aim()]
    setTrial(queue, undefined)
    void putBack(queue, left, came)
  }
  return (
    <Row gap={8} visible={letters().length > 0}>
      <Show when={canTry(props.queue) || trying()}>
        <Button
          testTag={`try-${name()}`}
          kind="primary"
          small={props.small}
          weight={1}
          loading={trying()}
          enabled={free()}
          onPress={() => void first()}
        >
          {trying() ? 'Waiting for it' : 'Try one first'}
        </Button>
      </Show>
      <Button
        testTag={`back-${name()}`}
        kind={canTry(props.queue) || trying() ? 'outline' : 'primary'}
        small={props.small}
        weight={canTry(props.queue) || trying() ? 0 : 1}
        enabled={free()}
        onPress={rest}
      >
        {letters().length === 1
          ? settled(trial())
            ? 'Put back the other one'
            : 'Put it back'
          : settled(trial())
            ? `Put back the other ${letters().length}`
            : `Put back ${letters().length}`}
      </Button>
      <Show when={props.look && letters().length === 1 && !trying()}>
        <Button testTag={`look-${name()}`} kind="outline" small={props.small} onPress={() => props.look?.()}>
          Look inside
        </Button>
      </Show>
    </Row>
  )
}
