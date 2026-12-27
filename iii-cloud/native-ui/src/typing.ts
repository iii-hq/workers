/**
 * What a person types into the draft of an environment, on its way to iii cloud. The field has it at once and never
 * waits for it: one value is on its way at a time, and the newest of each field goes after it. Each stays here, and in
 * its field, until iii cloud has it, whatever page is in front by then. What couldn't be saved stays until it is saved
 * or taken back.
 */

import { createSignal, iii, type JsonValue, onCleanup, untrack } from '@iii-dev/native-ui'
import { configKey, setDraft, unsavedText } from './actions-inside'
import { type Came, isBusy, leaves, named, waitsFor } from './change'
import type { Env } from './model/api'
import { type Config, type Field, idOf, said, same } from './model/config'
import { called, SECOND } from './model/words'
import { toast } from './store'

export interface Typed {
  env: Env
  worker: string
  key: string
  value: JsonValue
  /** It isn't on its way any more. */
  failed?: boolean
  /** What is said at its field; missing: it is on its way, or waits for what was asked before it. */
  says?: string
}
type Id = Pick<Field, 'worker' | 'key'>

export const SAVING = 'Saving what you typed'
const [all, setAll] = createSignal<ReadonlyMap<string, Typed>>(new Map())
/** How many signed in one after the other: what one of them typed is never sent as the next. */
let people = 0
leaves.push(() => {
  people++
  setAll(new Map())
})
const nameOf = (env: Env, f: Id) => `${env.id} ${idOf(f)}`
const put = (name: string, t?: Typed) =>
  setAll((had) => new Map([...had].filter(([x]) => x !== name).concat(t ? [[name, t]] : [])))
const inEnv = (env: Env) => [...all().values()].filter((t) => t.env.id === env.id)

export const typedOf = (env: Env, f: Id): Typed | undefined => all().get(nameOf(env, f))
/** Why what is typed can't be applied yet; null: iii cloud has all of it. */
export function unsaved(env: Env): string | null {
  const mine = inEnv(env)
  const failed = mine.find((t) => t.failed)
  return failed ? unsavedText(idOf(failed)) : mine.length ? SAVING : null
}
export const takeBack = (env: Env, f: Id): void => void put(nameOf(env, f))
export function type(env: Env, { worker, key }: Id, value: JsonValue): void {
  put(nameOf(env, { worker, key }), { env, worker, key, value })
  void go(env)
}

/** The fields in front of the person: what isn't saved is said at them, and of any other in passing. */
const seen = new Set<string>()
export function watch(env: Env, f: Id): void {
  const name = nameOf(env, f)
  seen.add(name)
  onCleanup(() => seen.delete(name))
}

const after = (ms: number) => new Promise<undefined>((on) => void setTimeout(() => on(undefined), ms))
/** So often it is asked once more after an answer that got lost, before it is only looked for. */
const TRIES = 3
const going = new Set<string>()
async function go(env: Env): Promise<void> {
  if (going.has(env.id)) return
  going.add(env.id)
  const lock = configKey(env)
  for (;;) {
    let t = untrack(() => inEnv(env)).find((x) => !x.failed)
    if (!t) break
    // What else was asked here is known first: it takes the draft as it is once it gets there.
    if (untrack(() => isBusy(lock) || waitsFor(lock))) {
      await after(SECOND)
      continue
    }
    const { worker, key, value } = t
    const name = nameOf(env, t)
    /** Nothing was typed there since, nor was it taken back. */
    const still = () => untrack(all).get(name) === t
    const say = (more: Partial<Typed>) => {
      if (still()) put(name, (t = { ...(t as Typed), ...more }))
    }
    const who = people
    const send = () => setDraft(env, { [worker]: { [key]: value } }, idOf({ worker, key }))
    let [came, late]: [Came<Config> | null, boolean] = [iii.env.online ? await send() : null, false]
    for (let n = 1; came?.is === 'not_known'; n++) {
      say({ says: 'No answer yet. It is asked again.' })
      const known: Came<Config> | null | undefined = await Promise.race([
        came.later,
        ...(n < TRIES ? [after(5 * SECOND)] : []),
      ])
      late = known !== undefined
      // The same once more is one change: it has the same key.
      came = late || who !== people ? (known ?? null) : await send()
    }
    const now =
      came?.is === 'done'
        ? came.gave.workers.flatMap((w) => w.fields).find((f) => idOf(f) === idOf({ worker, key }))
        : null
    if (came?.is === 'done' && (value === null || !now || same(now.draft, value))) {
      if (still()) put(name)
      continue
    }
    if (!still()) continue
    const not = unsavedText(idOf(t))
    const says = now
      ? `${not}: it is ${said(key, now.draft)} in the draft now.`
      : came
        ? came.says
        : `${not}: ${iii.env.online ? 'no answer came' : 'the engine isn’t connected'}.`
    say({ failed: true, says })
    // What was looked for was said already.
    if (!seen.has(name) && !late) toast(named(called(env), says), 'error')
  }
  going.delete(env.id)
}
