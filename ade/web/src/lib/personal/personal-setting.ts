import { useSyncExternalStore } from 'react'
import {
  type ChoiceValue,
  createKeptChoice,
  type EngineChoice,
} from '../kept-choice'
import list from './settings.json'

/**
 * A setting that is the person's, not the device's: chosen once, the same in
 * every browser on this engine. `settings.json` lists them all, with what each
 * can be, and the ADE worker makes the entries in `configuration` from the
 * same list (`personal.rs`). A setting that depends on the screen, such as a
 * width, isn't one of these.
 */
interface Listed {
  id: string
  name: string
  description: string
  default: ChoiceValue
  /** One of these words, */
  values?: readonly ChoiceValue[]
  /** or a whole number between two others. */
  from?: number
  to?: number
}
export const personalSettings: readonly Listed[] = list.settings

/** One of the entries above, and not a worker's of the same name. */
export function isPersonalConfiguration(entry: {
  id: string
  metadata?: unknown
}): boolean {
  return (
    personalSettings.some(({ id }) => id === entry.id) &&
    entry.metadata !== null &&
    typeof entry.metadata === 'object' &&
    'iii_console' in entry.metadata &&
    entry.metadata.iii_console === 'personal'
  )
}

/** The value if the list has it, else `null`: nothing chosen. */
export function readListed(
  { values, from, to }: Listed,
  value: unknown,
): ChoiceValue | null {
  if (values) return values.find((one) => one === value) ?? null
  return typeof value === 'number' &&
    Number.isInteger(value) &&
    from !== undefined &&
    to !== undefined &&
    value >= from &&
    value <= to
    ? value
    : null
}

export interface PersonalSetting<V extends ChoiceValue>
  extends EngineChoice<V> {
  /** What counts: the choice, else the default. */
  read(): V
  /** What the person chose, `null` for nothing. */
  chosen(): V | null
  /** `null` takes the choice back. A value the list doesn't have is none. */
  write(value: V | null): void
  subscribe(listener: () => void): () => void
  use(): V
}

const made: EngineChoice[] = []
/** Every setting that is in use on this page, for `EngineChoices`. */
export const settingsInUse = (): readonly EngineChoice[] => made

/**
 * One line per setting. `keptBefore` reads what this browser chose before the
 * setting followed the person: the first browser gives its choice to the
 * engine, a later one follows what is there.
 */
export function personalSetting<V extends ChoiceValue>(
  id: string,
  keptBefore?: () => unknown,
): PersonalSetting<V> {
  const listed = personalSettings.find((one) => one.id === id)
  if (!listed) throw new Error(`${id} isn't in settings.json`)
  const read = (value: unknown) => readListed(listed, value) as V | null
  const store = createKeptChoice<V, object>({
    entry: id,
    storageKey: `iii-setting:${id}`,
    read,
    more: { none: {}, read: () => ({}) },
    keptBefore: keptBefore && (() => read(keptBefore())),
    changed: () => store.tell(),
  })
  const now = (): V => store.kept().choice ?? (listed.default as V)
  const setting: PersonalSetting<V> = {
    entry: id,
    read: now,
    chosen: () => store.kept().choice,
    write(value) {
      const choice = read(value)
      if (value !== null && choice === null) return
      store.choose({ ...store.kept(), choice })
    },
    subscribe: store.subscribe,
    receive: store.receive,
    storeWith: store.storeWith,
    use: () => useSyncExternalStore(store.subscribe, now, now),
  }
  made.push(setting)
  return setting
}
