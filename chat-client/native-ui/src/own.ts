/** What the person set for themselves, and that they are here. */
import { createSignal, iii } from '@iii-dev/native-ui'
import { act, call, inside, onlyLooks, type Person, type Prefs } from './api'
import { online, people, status } from './state'

/** Who uses the app is active for ten minutes; it is said again after one at the soonest. */
const USED_EVERY = 60_000

/** Null until it was read. */
export const [prefs, showPrefs] = createSignal<Prefs | null>(null)

/** The person themselves, as the others see them. */
export const mine = () => people().find((p) => p.me)
/** Whether the team's server knows who is active and what people say of themselves. */
export const known = () => !!status()?.can.people
/** The dot beside a face. Without the server nobody knows who is there. */
export const dot = (person: Person | undefined) => (known() && online() && person?.active_now ? 'ok' : null)

/** Another number for each change: what was read before one is not shown after it. */
let chosen = 0
const team = () => status()?.team?.id

export async function readPrefs(): Promise<void> {
  const [before, of] = [chosen, team()]
  const found = await call<Prefs>('prefs::get')
  if (before === chosen && of === team()) showPrefs(found)
}

/** Shown at once. What could not be kept goes back to what it was, with the reason. */
export const setPrefs = (change: Partial<Prefs>) =>
  act(async () => {
    const [mine, of, before] = [++chosen, team(), prefs()]
    const last = () => mine === chosen && of === team()
    if (before) showPrefs({ ...before, ...change })
    try {
      const kept = await call<Prefs>('prefs::set', change)
      if (last()) showPrefs(kept)
    } catch (error) {
      if (last()) {
        showPrefs(before)
        // One before this may have been kept meanwhile.
        void readPrefs().catch(() => {})
      }
      throw error
    }
  })

let told = 0

/** The person did something here. The app does not tell of every touch: opening, writing and choosing count. */
export function used(): void {
  const now = Date.now()
  if (!iii.env.visible || now - told < USED_EVERY || !inside(status()) || onlyLooks(status())) return
  told = now
  void call('presence::set', { zone: iii.env.timeZone }).catch(() => {})
}
