/** What is typed in, and how high a page is without the keyboard that comes with it. No page asks the app for either. */
import {
  createEffect,
  createMemo,
  createRoot,
  createSignal,
  iii,
  onCleanup,
  TextField,
  type TextFieldProps,
} from '@iii-dev/native-ui'
import { type Box, laidOut } from '../model/box'

/** The field that is typed in. */
const [typed, setTyped] = createSignal<object | null>(null)

export function Field(props: TextFieldProps) {
  const me = {}
  const leave = () => setTyped((who) => (who === me ? null : who))
  onCleanup(leave)
  return <TextField {...props} onFocus={(on) => (on ? setTyped(me) : leave())} />
}

/** Whether a press opened a field: then it has the cursor, once. Drawn again it doesn't bring the keyboard back. */
export function usePressed(): { press: () => void; pressed: () => boolean } {
  let was = false
  return {
    press: () => {
      was = true
    },
    pressed: () => {
      const is = was
      was = false
      return is
    },
  }
}

/** Longer than a keyboard takes to come or to go, and its field to say so. */
const MOMENT = 1000
/** A phone or a tablet: its keyboard is drawn over the page. On a computer a low window is a low window at once. */
export const inHand = (): boolean => ['android', 'ios', 'ipados'].includes(iii.env.platform)

const box = createRoot(() => {
  const is = createMemo<Box>(() => ({ width: iii.env.width, height: iii.env.height }))
  const [stands, setStands] = createSignal<Box | null>(null)
  const box = createMemo<Box>((was) => laidOut(was, is(), !!typed(), !inHand() || stands() === is()), {
    width: 0,
    height: 0,
  })
  createEffect(() => {
    const now = is()
    if (typed() || box().height <= now.height) return
    const soon = setTimeout(() => setStands(now), MOMENT)
    onCleanup(() => clearTimeout(soon))
  })
  return box
})
/** How high the page is, a keyboard or not. */
export const high = (): number => box().height
/** Somebody types, and a keyboard may stand over the page: of one no higher than this it leaves room for only one thing. */
export const cramped = (): boolean => !!typed() && inHand() && high() < 1000
