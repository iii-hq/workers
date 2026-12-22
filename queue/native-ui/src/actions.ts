/** What a person does to messages and rules. Each says how it went; the next reading shows it on every view. */

import { createSignal, iii, type JsonObject, type JsonValue } from '@iii-dev/native-ui'
import { type Letter, type Moved, type Rules, readMoved } from './model/api'
import { configOf, type Form } from './model/rules'
import { count, grouped } from './model/time'
import {
  away,
  begin,
  beginTrial,
  deadOf,
  FN,
  finish,
  giveUp,
  hide,
  lettersOf,
  load,
  overview,
  queueOf,
  reread,
  sentTrial,
  setTrial,
  settle,
  why,
} from './store'

/** What this visit did to each queue's dead letters. */
export interface Went {
  back: number
  thrown: number
}
const [wents, setWents] = createSignal<ReadonlyMap<string, Went>>(new Map())
export const wentOf = (queue: string): Went | undefined => wents().get(queue)
function went(queue: string, back: number, thrown: number): void {
  const before = wents().get(queue) ?? { back: 0, thrown: 0 }
  setWents((all) => new Map(all).set(queue, { back: before.back + back, thrown: before.thrown + thrown }))
}

function online(): boolean {
  if (!iii.env.online) iii.ui.toast('The engine is not connected', 'error')
  return iii.env.online
}

/** What was asked of messages: done, not done as they were gone before, or null: nothing happened. */
export type Outcome = 'done' | 'gone' | null

/** `. 1 more gave up meanwhile: it is still here`, of the ones that nobody asked about. */
const others = (came: number): string =>
  came ? `. ${grouped(came)} more gave up meanwhile: ${came === 1 ? 'it is' : 'they are'} still here` : ''
/** Counts the ones that are there now and were not when this was called. */
function counting(queue: string): () => number {
  const before = new Set(lettersOf(queue).map((l) => l.id))
  return () => lettersOf(queue).filter((l) => !before.has(l.id)).length
}

/** One call for all of them, in the order they gave up in: some queues keep an order. */
async function move(fn: string, queue: string, ids: readonly string[]): Promise<Moved> {
  const place = new Map(deadOf(queue)?.letters.map((l, i) => [l.id, i]))
  const message_ids = [...ids].sort((a, b) => (place.get(a) ?? 0) - (place.get(b) ?? 0))
  return readMoved(await iii.call(fn, { queue, message_ids }, { timeoutMs: 120_000 }))
}

/** On RabbitMQ one that is not found may be in the hands of another worker that looks at the same messages. */
export const mayBeHeld = (): boolean => overview()?.adapter === 'rabbitmq'

/** What is said of one that was not found. */
export const notFound = (name = 'It'): string =>
  mayBeHeld() ? `${name} isn’t in the line now. Another worker may be holding it.` : `${name} was not there any more`

/** `33 went back, 2 were already gone`; null when all did what was asked. */
function shortBy(asked: number, { moved, gone }: Moved, did: string): string | null {
  if (!gone.length) return null
  const [n, one] = [grouped(gone.length), gone.length === 1]
  if (moved.length) {
    return mayBeHeld()
      ? `${grouped(moved.length)} ${did}. ${n} ${one ? 'isn’t' : 'aren’t'} in the line now: another worker may be holding ${one ? 'it' : 'them'}`
      : `${grouped(moved.length)} ${did}, ${n} ${one ? 'was' : 'were'} already gone`
  }
  if (asked === 1) return notFound()
  return mayBeHeld()
    ? `None of the ${grouped(asked)} is in the line now. Another worker may be holding them.`
    : `None of the ${grouped(asked)} was there any more`
}

/** The broker took what goes back and did not say so in time: it is neither done nor undone. */
const UNCONFIRMED = /may still go back/

/** No answer: the call may have done its work all the same. What is on the list now tells. */
async function afterError(queue: string, ids: readonly string[], didnt: [one: string, many: string], error: string) {
  hide(queue, ids, false)
  await reread(queue)
  const there = new Set(lettersOf(queue).map((l) => l.id))
  const left = ids.filter((id) => there.has(id)).length
  if (UNCONFIRMED.test(error)) {
    const said =
      ids.length === 1
        ? 'it may still go back'
        : `some may still go back. ${grouped(left)} of ${grouped(ids.length)} are still here`
    iii.ui.toast(`The broker didn’t confirm; ${said}`, 'error')
    return
  }
  const said =
    left === ids.length
      ? didnt[ids.length === 1 ? 0 : 1]
      : ids.length === 1
        ? 'It left the list, but the queue didn’t say it went'
        : `${grouped(ids.length - left)} of ${grouped(ids.length)} left the list, but the queue didn’t say they went`
  iii.ui.toast(`${said}: ${error}`, 'error')
}

/** Puts messages back in line, now. Resolves with how many went. */
async function putBackNow(queue: string, ids: readonly string[]): Promise<number> {
  try {
    const answer = await move(FN.redriveMessages, queue, ids)
    settle(queue, ids)
    if (answer.moved.length) went(queue, answer.moved.length, 0)
    const said = shortBy(ids.length, answer, 'went back')
    if (said) iii.ui.toast(said)
    void load()
    return answer.moved.length
  } catch (e) {
    await afterError(queue, ids, ['It didn’t go back', 'They didn’t go back'], why(e))
    return 0
  }
}

/**
 * Puts messages back in line, with a way out for as long as the toast stays:
 * the call goes when it leaves, or when the app does. `came`: so many more are
 * there that the person had not seen.
 */
export async function putBack(queue: string, letters: readonly Letter[], came = 0): Promise<number> {
  if (!letters.length || !online() || !begin(queue)) return 0
  const ids = letters.map((l) => l.id)
  hide(queue, ids, true)
  void finish(queue)
  const said = ids.length === 1 ? 'It goes back in line' : `${count(ids.length, 'message')} go back in line`
  const undo = await Promise.race([
    iii.ui.toast(`${said}${others(came)}`, { kind: 'success', action: 'Undo' }),
    away().then(() => false),
  ])
  if (undo) {
    hide(queue, ids, false)
    return 0
  }
  return putBackNow(queue, ids)
}

/** Puts back every message of a queue in one call: for more than this app reads. */
export async function putBackAll(queue: string, total: number): Promise<void> {
  if (!online() || !begin(queue)) return
  const sure = await iii.ui.confirm({
    title: `Put back all ${grouped(total)}?`,
    message: `Everything that gave up in ${queue} goes to the end of its line, also what isn’t shown here.`,
    confirm: `Put back ${grouped(total)}`,
  })
  if (!sure) return giveUp(queue)
  try {
    const { redriven } = await iii.call<{ redriven: number }>(FN.redrive, { queue }, { timeoutMs: 120_000 })
    went(queue, redriven, 0)
    iii.ui.toast(`${count(redriven, 'message')} went back in line`, 'success')
  } catch (e) {
    const unconfirmed = 'The broker didn’t confirm; it may still go back'
    iii.ui.toast(UNCONFIRMED.test(why(e)) ? unconfirmed : `Couldn’t put them back: ${why(e)}`, 'error')
  }
  await reread(queue)
  await finish(queue)
}

/** Deletes messages for good, after asking. `came` as in {@link putBack}. */
export async function throwAway(
  queue: string,
  letters: readonly Letter[],
  { name, came = 0 }: { name?: string; came?: number } = {},
): Promise<Outcome> {
  if (!letters.length || !online() || !begin(queue)) return null
  const n = letters.length
  const more = counting(queue)
  const sure = await iii.ui.confirm({
    title: n === 1 ? `Throw away ${name ?? 'this message'}?` : `Throw away ${count(n, 'message')}?`,
    message:
      n === 1 ? 'It is deleted for good, and nobody gets it.' : 'They are deleted for good, and nobody gets them.',
    confirm: n === 1 ? 'Throw away' : `Throw away ${grouped(n)}`,
    destructive: true,
  })
  if (!sure) {
    giveUp(queue)
    return null
  }
  const ids = letters.map((l) => l.id)
  hide(queue, ids, true)
  try {
    const answer = await move(FN.discardMessages, queue, ids)
    settle(queue, ids)
    if (answer.moved.length) went(queue, 0, answer.moved.length)
    const said = shortBy(n, answer, 'thrown away') ?? (n === 1 ? 'Thrown away' : `${grouped(n)} thrown away`)
    iii.ui.toast(`${said}${others(came + more())}`)
    return answer.moved.length ? 'done' : 'gone'
  } catch (e) {
    await afterError(queue, ids, ['It is still here', 'They are still here'], why(e))
    return null
  } finally {
    void finish(queue)
  }
}

/** Puts one back with `call` and follows it. `call` says whether it was there. */
async function follow(
  queue: string,
  letter: Letter,
  data: JsonValue,
  call: () => Promise<boolean>,
  hideFirst: boolean,
): Promise<Outcome> {
  if (!online() || !begin(queue)) return null
  // Before it hides: its name comes from the others.
  const trial = beginTrial(queue, { ...letter, data })
  if (hideFirst) hide(queue, [letter.id], true)
  try {
    // What was handled before it goes must not pass for this one.
    await load()
    const delivered = queueOf(queue)?.delivered ?? null
    const there = await call()
    settle(queue, [letter.id])
    if (there) {
      went(queue, 1, 0)
      sentTrial(queue, { ...trial, delivered })
    } else {
      setTrial(queue, undefined)
      iii.ui.toast(notFound(trial.name))
    }
    return there ? 'done' : 'gone'
  } catch (e) {
    setTrial(queue, undefined)
    await afterError(queue, [letter.id], [`${trial.name} didn’t go back`, ''], why(e))
    return null
  } finally {
    void finish(queue)
  }
}

/** Puts one back alone and follows it. */
export const tryOne = (queue: string, letter: Letter): Promise<Outcome> =>
  follow(
    queue,
    letter,
    letter.data,
    async () => (await move(FN.redriveMessages, queue, [letter.id])).moved.length > 0,
    true,
  )

/** A value put in a message, by where it is in what the function gets. */
export interface Change {
  path: readonly (string | number)[]
  value: JsonValue
}

/**
 * Makes changes in a message and puts it back, in one step of the worker.
 * Only the changes go: the rest stays as it is stored, to the last digit.
 */
export const replace = (queue: string, letter: Letter, data: JsonValue, changes: readonly Change[]): Promise<Outcome> =>
  follow(
    queue,
    letter,
    data,
    async () =>
      (
        await iii.call<{ replaced: boolean }>(FN.replace, {
          queue,
          message_id: letter.id,
          changes: changes as unknown as JsonValue,
        })
      ).replaced,
    false,
  )

/** Sends one message to a topic. */
export async function publish(topic: string, data: JsonValue): Promise<boolean> {
  if (!online()) return false
  try {
    await iii.call(FN.publish, { topic, data })
    return true
  } catch (e) {
    iii.ui.toast(`Couldn’t send it: ${why(e)}`, 'error')
    return false
  } finally {
    void load()
  }
}

/** Saves a queue's rules. The toast has the way back. */
export async function saveRules(queue: string, rules: Rules, form: Form, said: string): Promise<boolean> {
  if (!online()) return false
  const define = async (config: JsonObject) => {
    try {
      await iii.call(FN.define, { queue, config })
      return true
    } catch (e) {
      iii.ui.toast(`Couldn’t save the rules: ${why(e)}`, 'error')
      return false
    } finally {
      await load()
    }
  }
  if (!(await define(configOf(rules, form)))) return false
  void iii.ui.toast(said, { kind: 'success', action: 'Undo' }).then(async (undo) => {
    if (undo && (await define(rules.all))) iii.ui.toast('The rules are as they were')
  })
  return true
}

/** The letters a view acts on now: the ones in `ids` that are still there. */
export const stillThere = (queue: string, ids: ReadonlySet<string>): Letter[] =>
  lettersOf(queue).filter((l) => ids.has(l.id))

/** Whether a named queue is what `name` is: raw data can't be published to it. */
export const isNamed = (name: string): boolean => !!queueOf(name)?.rules
