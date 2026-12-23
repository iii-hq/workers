/** The box this device gives a page, and what a person set for driving, kept here. */
import { type Accessor, createMemo, createRoot, createSignal, iii, type JsonValue } from '@iii-dev/native-ui'
import { type Chord, FIRST, MOST, readKeys } from './model/keys'

/** The box of a page. A keyboard that comes up takes some of its height, and is no other box: the width stays. */
export const box = createRoot(() =>
  createMemo(
    (was: { width: number; height: number }) => {
      const { width, height, platform } = iii.env
      return { width, height: width === was.width && platform !== 'macos' ? Math.max(was.height, height) : height }
    },
    { width: 0, height: 0 },
    { equals: (a, b) => a.width === b.width && a.height === b.height },
  ),
)
/** A phone on its side is as wide as a window, and lower than any. */
const LOW = 480
export const isLow = (): boolean => box().height > 0 && box().height < LOW
/** The keys, the field and the bars would leave a strip of the picture: a small foldable, closed. */
const SHORT = 640

interface Kept<T> {
  (): T
  set: (value: T) => void
}

const reads: (() => Promise<unknown>)[] = []

/** `read` says what was kept, or null for nothing that can be used. */
const kept = <T extends JsonValue>(name: string, first: T, read: (raw: unknown) => T | null): Kept<T> =>
  createRoot(() => {
    const [value, setValue] = createSignal<T>(first)
    let said = false
    reads.push(() =>
      iii.storage.get(name).then(
        (raw) => {
          const was = read(raw)
          // What the person said meanwhile counts.
          if (was !== null && !said) setValue(() => was)
        },
        () => undefined,
      ),
    )
    return Object.assign(value, {
      set: (next: T) => {
        said = true
        setValue(() => next)
        iii.storage.set(name, next).catch(() => iii.ui.toast('This device didn’t keep that', 'error'))
      },
    })
  })
const yesOrNo = (raw: unknown): boolean | null => (typeof raw === 'boolean' ? raw : null)

/** The computer takes the shape of this screen while it is driven from here. */
export const fits = kept('fits', true, yesOrNo)
const shown = kept<boolean | null>('controls', null, yesOrNo)
/** The keys and the field are on screen; without them the picture has their room, as it needs on a short screen. */
export const controls = (): boolean => shown() ?? (isLow() || box().height >= SHORT)
export const showControls = (on: boolean): void => shown.set(on)
const chords = kept<Chord[]>('keys', [...FIRST], readKeys)
export const keys: Accessor<Chord[]> = chords
export const setKeys = (next: readonly Chord[]): void => chords.set([...new Set(next)].slice(0, MOST))

const pads = kept('trackpad', false, yesOrNo)
/** A finger covers what it presses. A mouse has a pointer of its own. */
export const canPad = (): boolean => iii.env.platform !== 'macos'
/** The picture is a trackpad: a drag moves the pointer and a tap clicks where that is. */
export const trackpad = (): boolean => canPad() && pads()
export const setTrackpad = (on: boolean): void => pads.set(on)

const [known, setKnown] = createRoot(() => createSignal(false))

/** What was kept has been read: before that, nothing is done to a computer by it. */
export { known }

let reading: Promise<void> | null = null
export const readDevice = (): Promise<void> => {
  reading ??= Promise.all(reads.map((read) => read())).then(() => void setKnown(true))
  return reading
}
