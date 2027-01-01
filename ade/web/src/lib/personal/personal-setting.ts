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
  unit?: string
  /** An agent may change it when the person asks. */
  agent?: boolean
}
export const personalSettings: readonly Listed[] = list.settings

/** What agents changed in them, until the person has seen it (`by-agent.ts`). */
export const BY_AGENT_ENTRY = 'console-settings-by-agent'

/** One of the entries above, and not a worker's of the same name. */
export function isPersonalConfiguration(entry: {
  id: string
  metadata?: unknown
}): boolean {
  const mark =
    entry.id === BY_AGENT_ENTRY
      ? 'personal-by-agent'
      : personalSettings.some(({ id }) => id === entry.id) && 'personal'
  return (
    mark !== false &&
    entry.metadata !== null &&
    typeof entry.metadata === 'object' &&
    'iii_console' in entry.metadata &&
    entry.metadata.iii_console === mark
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

/** A value as a person reads it, the default for nothing chosen. */
export const inWords = (
  { unit, default: standard }: Listed,
  value: ChoiceValue | null,
): string => {
  const text = String(value ?? standard)
  return unit
    ? `${text} ${unit}`
    : `${text.charAt(0).toUpperCase()}${text.slice(1)}`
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
  /** A hook. Not called just `use`: the React Compiler wouldn't know it for one. */
  useValue(): V
}

/** What this browser had before it first met the engine, where another
 *  device had chosen something else. The engine's counts meanwhile. */
export interface Difference {
  id: string
  name: string
  had: string
  now: string
}
interface InUse extends EngineChoice {
  chosen(): ChoiceValue | null
  write(value: ChoiceValue | null): void
  subscribe(listener: () => void): () => void
  difference(): Difference | null
  settle(everywhere: boolean): void
}

const made: InUse[] = []
/** Every setting that is in use on this page, for `EngineChoices`. */
export const settingsInUse = (): readonly InUse[] => made

let last: readonly Difference[] = []
function differences(): readonly Difference[] {
  const next = made.flatMap((setting) => setting.difference() ?? [])
  if (JSON.stringify(next) !== JSON.stringify(last)) last = next
  return last
}
export function subscribeSettings(listener: () => void): () => void {
  const offs = made.map((setting) => setting.subscribe(listener))
  return () => {
    for (const off of offs) off()
  }
}
export const useDifferences = (): readonly Difference[] =>
  useSyncExternalStore(subscribeSettings, differences, differences)

/** The person's answer to all of them: what this browser had counts
 *  everywhere, or it is forgotten. */
export function settleDifferences(everywhere: boolean): void {
  for (const setting of made) setting.settle(everywhere)
}

/**
 * One line per setting. `keptBefore` reads what this browser chose before the
 * setting followed the person: the first browser gives its choice to the
 * engine, a later one follows what is there and asks once if its own was
 * another (`useDifferences`).
 */
export function personalSetting<V extends ChoiceValue>(
  id: string,
  keptBefore?: () => unknown,
): PersonalSetting<V> {
  const listed = personalSettings.find((one) => one.id === id)
  if (!listed) throw new Error(`${id} isn't in settings.json`)
  const read = (value: unknown) => readListed(listed, value) as V | null
  const store = createKeptChoice<V, { had: V | null }>({
    entry: id,
    storageKey: `iii-setting:${id}`,
    read,
    more: { none: { had: null }, read: (raw) => ({ had: read(raw.had) }) },
    keptBefore: keptBefore && (() => read(keptBefore())),
    replaced: (had) => ({ had }),
    changed: () => store.tell(),
  })
  // Where it was kept before is written anew without it.
  if (store.kept().choice !== null) store.keep(store.kept())
  const now = (): V => store.kept().choice ?? (listed.default as V)
  const setting: PersonalSetting<V> & InUse = {
    entry: id,
    read: now,
    chosen: () => store.kept().choice,
    write(value) {
      const choice = read(value)
      if (value !== null && choice === null) return
      store.choose({ ...store.kept(), choice, had: null })
    },
    difference() {
      const { had } = store.kept()
      return had === null
        ? null
        : {
            id,
            name: listed.name,
            had: inWords(listed, had),
            now: inWords(listed, now()),
          }
    },
    settle(everywhere) {
      const kept = store.kept()
      if (kept.had === null) return
      if (everywhere) return setting.write(kept.had)
      store.keep({ ...kept, had: null })
      store.tell()
    },
    subscribe: store.subscribe,
    receive: store.receive,
    storeWith: store.storeWith,
    useValue: () => useSyncExternalStore(store.subscribe, now, now),
  }
  made.push(setting)
  return setting
}
