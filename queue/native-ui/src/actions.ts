/** What a person does to messages and rules. Each says how it went; the next reading shows it on every view. */

import { createSignal, iii, type JsonObject, type JsonValue } from '@iii-dev/native-ui'
import type { Letter, Rules } from './model/api'
import { configOf, type Form } from './model/rules'
import { count, grouped } from './model/time'
import {
  away,
  beginTrial,
  FN,
  hide,
  lettersOf,
  load,
  loadDead,
  queueOf,
  reread,
  sentTrial,
  setTrial,
  why,
} from './store'

/** How many calls at once when there is one for each message. */
const AT_ONCE = 4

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

/** One call for each id, a few at a time. What failed, and why the first of them did. */
async function each(ids: readonly string[], one: (id: string) => Promise<unknown>) {
  const failed: string[] = []
  let error = ''
  let next = 0
  const lane = async () => {
    while (next < ids.length) {
      const id = ids[next++]
      try {
        await one(id)
      } catch (e) {
        failed.push(id)
        error ||= why(e)
      }
    }
  }
  await Promise.all(Array.from({ length: Math.min(AT_ONCE, ids.length) }, lane))
  return { failed, error }
}

/** Puts messages back in line, now. Resolves with how many went. */
async function putBackNow(queue: string, ids: readonly string[]): Promise<number> {
  const { failed, error } = await each(ids, (message_id) => iii.call(FN.redriveMessage, { queue, message_id }))
  const back = ids.length - failed.length
  if (back) went(queue, back, 0)
  if (failed.length) {
    hide(queue, failed, false)
    iii.ui.toast(
      ids.length === 1
        ? `It didn’t go back: ${error}`
        : `${back} of ${ids.length} went back, the others are still here: ${error}`,
      'error',
    )
  }
  void reread(queue, ids)
  return back
}

/**
 * Puts messages back in line, with a way out for as long as the toast stays:
 * the calls go when it leaves, or when the app does.
 */
export async function putBack(queue: string, letters: readonly Letter[]): Promise<number> {
  if (!letters.length || !online()) return 0
  const ids = letters.map((l) => l.id)
  hide(queue, ids, true)
  const undo = await Promise.race([
    iii.ui.toast(ids.length === 1 ? 'It goes back in line' : `${count(ids.length, 'message')} go back in line`, {
      kind: 'success',
      action: 'Undo',
    }),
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
  if (!online()) return
  const sure = await iii.ui.confirm({
    title: `Put back all ${grouped(total)}?`,
    message: `Everything that gave up in ${queue} goes to the end of its line, also what isn’t shown here.`,
    confirm: `Put back ${grouped(total)}`,
  })
  if (!sure) return
  try {
    const { redriven } = await iii.call<{ redriven: number }>(FN.redrive, { queue }, { timeoutMs: 120_000 })
    went(queue, redriven, 0)
    iii.ui.toast(`${count(redriven, 'message')} went back in line`, 'success')
  } catch (e) {
    iii.ui.toast(`Couldn’t put them back: ${why(e)}`, 'error')
  }
  await load()
  await loadDead(queue)
}

/** Deletes messages for good, after asking. True when they are gone. */
export async function throwAway(queue: string, letters: readonly Letter[], name?: string): Promise<boolean> {
  if (!letters.length || !online()) return false
  const n = letters.length
  const sure = await iii.ui.confirm({
    title: n === 1 ? `Throw away ${name ?? 'this message'}?` : `Throw away ${count(n, 'message')}?`,
    message:
      n === 1 ? 'It is deleted for good, and nobody gets it.' : 'They are deleted for good, and nobody gets them.',
    confirm: n === 1 ? 'Throw away' : `Throw away ${grouped(n)}`,
    destructive: true,
  })
  if (!sure) return false
  const ids = letters.map((l) => l.id)
  hide(queue, ids, true)
  const { failed, error } = await each(ids, (message_id) => iii.call(FN.discard, { queue, message_id }))
  if (failed.length < n) went(queue, 0, n - failed.length)
  if (failed.length) {
    hide(queue, failed, false)
    iii.ui.toast(
      n === 1
        ? `It is still here: ${error}`
        : `${n - failed.length} of ${n} thrown away, the others are still here: ${error}`,
      'error',
    )
  } else iii.ui.toast(n === 1 ? 'Thrown away' : `${grouped(n)} thrown away`)
  void reread(queue, ids)
  return failed.length < n
}

/** Puts one back alone and follows it. */
export async function tryOne(queue: string, letter: Letter): Promise<boolean> {
  if (!online()) return false
  // Before it hides: its name comes from the others.
  const trial = beginTrial(queue, letter)
  hide(queue, [letter.id], true)
  try {
    const answer = await iii.call<{ redriven: number }>(FN.redriveMessage, { queue, message_id: letter.id })
    if (answer.redriven === 0) throw new Error('it was not there any more')
    went(queue, 1, 0)
    sentTrial(queue, trial)
    void load()
    return true
  } catch (e) {
    hide(queue, [letter.id], false)
    setTrial(queue, undefined)
    iii.ui.toast(`Couldn’t put ${trial.name} back: ${why(e)}`, 'error')
    void load()
    return false
  }
}

/** Swaps a message's data and puts it back, in one step of the worker. */
export async function replace(queue: string, letter: Letter, data: JsonValue): Promise<boolean> {
  if (!online()) return false
  const trial = beginTrial(queue, { ...letter, data })
  try {
    const answer = await iii.call<{ replaced: boolean }>(FN.replace, { queue, message_id: letter.id, data })
    if (!answer.replaced) throw new Error('it was not there any more')
    hide(queue, [letter.id], true)
    went(queue, 1, 0)
    sentTrial(queue, trial)
    void load()
    return true
  } catch (e) {
    setTrial(queue, undefined)
    iii.ui.toast(`Couldn’t put ${trial.name} back: ${why(e)}`, 'error')
    void load()
    return false
  }
}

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
