/**
 * `/usage-limits`: which accounts exist is read when a chat needs to know
 * whether the command makes sense for it, and again with the figures each time
 * somebody opens them. While a chat has no known accounts, a `/` menu that opens
 * asks once more; an open panel follows `harness::accounts::on-changed`. Reading
 * costs nothing and starts no agent.
 */
import {
  useCallback,
  useEffect,
  useMemo,
  useState,
  useSyncExternalStore,
} from 'react'
import {
  type AccountFamily,
  familyOf,
  mergeFamilies,
  readFamilies,
  readUsageNow,
  standsIn,
  withUsage,
} from '@/lib/account-limits'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { getIiiClient } from '@/lib/iii-client'
import { onMenuOpen } from '@/lib/slash-lists'

/** After a list that didn't come, while a chat still needs it: each time
 *  twice as long, up to the most. */
const AGAIN_MS = 20_000
const AGAIN_MOST_MS = 60_000
const ACCOUNTS_CHANGED = 'harness::accounts::on-changed'
/** iii:: keeps its deliveries out of the traces. */
const CHANGED_FN = 'iii::console::accounts_changed'

/** Null until the harness has said which accounts there are. */
let families: readonly AccountFamily[] | null = null
let reading: Promise<void> | null = null
let again: ReturnType<typeof setTimeout> | undefined
let wait = AGAIN_MS
let openings = 0
const listeners = new Set<() => void>()
/** How many panels are open. */
let panels = 0
let unobserve: (() => void) | null = null

function set(next: readonly AccountFamily[] | null): void {
  families = next
  for (const listener of listeners) listener()
}

function readList(): Promise<void> {
  clearTimeout(again)
  reading ??= getIiiClient()
    .then(readFamilies)
    .then(
      (next) => {
        wait = AGAIN_MS
        set(mergeFamilies(families ?? [], next))
      },
      () => {
        if ((families && panels === 0) || listeners.size === 0) return
        again = setTimeout(readList, wait)
        wait = Math.min(wait * 2, AGAIN_MOST_MS)
      },
    )
    .finally(() => {
      reading = null
    })
  return reading
}

let late = false

/** Reads the list for a change. A reading on its way can be from before it. */
function readChanged(): void {
  if (!reading) return void readList()
  if (late) return
  late = true
  void reading.then(() => {
    late = false
    return readList()
  })
}

/** Observes the accounts until the answer is called. */
function observeAccounts(): () => void {
  const offs: (() => void)[] = []
  let over = false
  void getIiiClient()
    .then((client) => {
      if (over) return
      const fn = `${CHANGED_FN}::${Math.random().toString(36).slice(2, 10)}`
      offs.push(client.on(fn, readChanged))
      offs.push(client.observe(ACCOUNTS_CHANGED, `${fn}::${client.browserId}`))
    })
    .catch(() => {
      // No engine: what was read stays, and opening it again reads.
    })
  return () => {
    over = true
    for (const off of offs) off()
  }
}

/** Follows the accounts while a panel is open, once for all of them. Never
 *  longer: tmux looks every second while somebody observes them. */
function follow(): () => void {
  panels += 1
  unobserve ??= observeAccounts()
  return () => {
    panels -= 1
    if (panels > 0) return
    unobserve?.()
    unobserve = null
  }
}

/** When each account of `family` was last read. */
const agesOf = (family: AccountFamily): Ages =>
  new Map(family.accounts.map(({ id, usage }) => [id, usage?.asOfMs ?? 0]))

/** The accounts of `opened` and their figures, read now. `before` is told
 *  how old they were, once the list has come. */
async function readFigures(
  opened: AccountFamily,
  before: (ages: Ages) => void,
): Promise<void> {
  const { id } = opened
  const client = await getIiiClient()
  await readList()
  const family = families?.find((known) => known.id === id)
  if (!family || family.accounts.length === 0 || standsIn(family, opened)) {
    throw new Error('Nobody knows these accounts just now.')
  }
  before(agesOf(family))
  const usage = await readUsageNow(client, family)
  // Onto the accounts as they are by now: the list may have been read again.
  const next = (families ?? []).map((now) =>
    now.id === id ? withUsage(now, usage) : now,
  )
  set(mergeFamilies(families ?? [], next))
  const missing = family.accounts.find((account) => !usage.has(account.id))
  if (missing) throw new Error(`Nobody answered for ${missing.name}.`)
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
    if (listeners.size === 0) clearTimeout(again)
  }
}
const getFamilies = () => families

/** By account, as its worker stamped it; 0: never. */
type Ages = ReadonlyMap<string, number>

export interface OpenUsageLimits {
  family: AccountFamily
  reading: boolean
  /** The reading it was opened with didn't come, or not for all: how old the
   *  figures were before it. Newer ones are not what failed. */
  failed: Ages | null
}

/** `runsOn`: the harness of a chat, or the provider in iii's own loop. */
export function useUsageLimits(
  runsOn: string | null | undefined,
  enabled = true,
): {
  /** What is on screen; null while it is closed. */
  shown: OpenUsageLimits | null
  /** Null where nobody knows any limits: the command isn't offered there. */
  open: (() => void) | null
  /** Nobody can say yet whether there are any. */
  pending: boolean
  close: () => void
} {
  const caps = useChatCapabilities(enabled)
  const asks = enabled && caps.accounts
  const all = useSyncExternalStore(subscribe, getFamilies, getFamilies)
  const family = asks && all ? familyOf(all, runsOn) : null
  const id = family?.id ?? null
  // An owner that was away when the list was read may be back, or somebody has
  // signed in since. For an agent without accounts that never comes, so nothing
  // is observed for it: who opens the menu is told.
  const missing = asks && id === null ? runsOn : null
  useEffect(() => {
    if (!missing) return
    void readList()
    return onMenuOpen(() => void readList())
  }, [missing])
  const [state, setState] = useState<{
    runsOn: string | null | undefined
    /** As last seen: its worker can go away while somebody reads. */
    family: AccountFamily
    opening: number
    reading: boolean
    failed: Ages | null
  } | null>(null)
  // What is open follows the list. It closes when another model or harness was
  // picked: those limits are not this chat's.
  if (
    state &&
    (state.runsOn !== runsOn ||
      (family && family !== state.family && !standsIn(family, state.family)))
  ) {
    setState(
      family?.id === state.family.id ? { ...state, runsOn, family } : null,
    )
  }

  const open = useMemo(() => {
    if (!family) return null
    return () => {
      const opening = ++openings
      setState({ runsOn, family, opening, reading: true, failed: null })
      const ended = (failed: Ages | null) =>
        setState((now) =>
          now?.opening === opening ? { ...now, reading: false, failed } : now,
        )
      let ages = agesOf(family)
      const reading = readFigures(family, (before) => {
        ages = before
      })
      void reading.then(
        () => ended(null),
        () => ended(ages),
      )
    }
  }, [runsOn, family])
  const close = useCallback(() => setState(null), [])
  const isOpen = state !== null
  useEffect(() => (isOpen ? follow() : undefined), [isOpen])
  return {
    shown: state,
    open,
    pending: asks && all === null,
    close,
  }
}

/** Tests: forget everything. */
export function resetUsageLimitsForTests(): void {
  wait = AGAIN_MS
  clearTimeout(again)
  reading = null
  late = false
  panels = 0
  unobserve = null
  set(null)
}
