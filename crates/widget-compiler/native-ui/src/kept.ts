/**
 * What the person set in the widget, kept by the app on this device alone. It is
 * the storage that a worker's own screens have: the app gives a widget a file of
 * its own, the same in each place where it is drawn.
 */
import { type Accessor, type IiiError, type JsonValue, type Setter, iii as sdk } from '@iii-dev/native-ui'
import { createSignal, untrack } from 'solid-js'

const isList = Array.isArray
const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !isList(value)

/** Whether `value` is of the shape of `like`. One that is null, or a list with nothing in it, says none. */
function fits(value: unknown, like: unknown): boolean {
  if (like === null || like === undefined) return true
  if (isList(like)) return isList(value) && (!like.length || value.every((one) => fits(one, like[0])))
  if (isObject(like))
    return isObject(value) && Object.keys(like).every((name) => name in value && fits(value[name], like[name]))
  return typeof value === typeof like
}

/** By name: two parts of a widget that keep the same have the same. */
const all = new Map<string, [Accessor<JsonValue>, Setter<JsonValue>]>()

/**
 * As `createSignal`, under a `name` of its own, and kept on this device for what
 * the person set: it is there when the widget is opened again, in each place where
 * it is drawn, and in a new version of it. What was kept and has another shape than
 * `initial` is left out, and so is what `may` says no to. At most 16 names and
 * 8 KiB in all. The agent never gets it. Not for a password or a key.
 */
export function useKept<T>(name: string, initial: T, may?: (value: T) => boolean): [Accessor<T>, Setter<T>] {
  const known = all.get(name)
  if (known) return known as unknown as [Accessor<T>, Setter<T>]
  const [get, put] = createSignal(initial as JsonValue)
  let set = false
  const keep = (next?: unknown) => {
    const before = untrack(get)
    // A function takes the last one, as with any signal.
    const value = put(next as JsonValue)
    set = true
    if (value !== before) sdk.storage.set(name, value).catch(untaken)
    return value
  }
  sdk.storage
    .get(name)
    .then((value) => {
      if (set || value === null || !fits(value, initial)) return
      if (!may || may(value as T)) put(() => value)
    })
    // An app that keeps nothing for a widget, or a `may` that throws: it stays the first one.
    .catch(() => {})
  const made = [get, keep as Setter<JsonValue>] as const
  all.set(name, [...made])
  return made as unknown as [Accessor<T>, Setter<T>]
}

/** It is a signal all the same. That it is too much is for who wrote the widget. */
function untaken(error: IiiError) {
  if (error.code === 'quota')
    sdk.reportError(new Error('useKept: this is more than is kept for a widget, 16 names and 8 KiB in all.'))
}
