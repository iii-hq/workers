/**
 * What one event may cause only once in a browser, however many windows hear
 * of it: a sound, a system notice. A Web Lock where there is one, else a
 * reservation in IndexedDB; what was done is remembered in localStorage.
 */

// Named after the bell, its first user: renaming would forget its claims.
const CLAIMS_KEY = 'iii-completion-bell-claims'
const CLAIM_MAX_AGE_MS = 10 * 60 * 1_000
const LOCK_NAME = 'iii-console-completion-bell'
/** The remembered claims are one list: one window at a time writes it. */
const CLAIMS_LOCK_NAME = 'iii-console-completion-bell-claims'
const CLAIM_DATABASE_NAME = 'iii-completion-bell'
const CLAIM_STORE_NAME = 'claims'
const CLAIM_DATABASE_VERSION = 1
const RESERVATION_LEASE_MS = 30_000
const CLAIM_CHANNEL_NAME = 'iii-completion-bell-claims'

type NavigatorWithLocks = Navigator & {
  locks?: {
    request<T>(name: string, callback: () => T | PromiseLike<T>): Promise<T>
  }
}

interface ClaimRecord {
  eventKey: string
  owner: string
  state: 'pending' | 'claimed'
  expiresAt: number
}

type ReservationResult =
  | { state: 'reserved' }
  | { state: 'claimed' }
  | { state: 'pending'; expiresAt: number }

function activeLocalClaims(now: number): Record<string, number> {
  if (typeof localStorage === 'undefined') return {}
  try {
    const stored = localStorage.getItem(CLAIMS_KEY)
    const parsed = stored ? (JSON.parse(stored) as Record<string, number>) : {}
    return Object.fromEntries(
      Object.entries(parsed).filter(
        ([, timestamp]) =>
          typeof timestamp === 'number' && timestamp >= now - CLAIM_MAX_AGE_MS,
      ),
    )
  } catch {
    return {}
  }
}

function hasActiveLocalClaim(eventKey: string): boolean {
  return activeLocalClaims(Date.now())[eventKey] !== undefined
}

function saveLocalClaim(eventKey: string): void {
  if (typeof localStorage === 'undefined') return
  try {
    const now = Date.now()
    localStorage.setItem(
      CLAIMS_KEY,
      JSON.stringify({ ...activeLocalClaims(now), [eventKey]: now }),
    )
  } catch {
    /* storage is best effort; what was done still counts in this tab */
  }
}

function openClaimsDatabase(): Promise<IDBDatabase> {
  if (typeof indexedDB === 'undefined') {
    return Promise.reject(new Error('IndexedDB is unavailable'))
  }
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(CLAIM_DATABASE_NAME, CLAIM_DATABASE_VERSION)
    request.onupgradeneeded = () => {
      if (!request.result.objectStoreNames.contains(CLAIM_STORE_NAME)) {
        request.result.createObjectStore(CLAIM_STORE_NAME, {
          keyPath: 'eventKey',
        })
      }
    }
    request.onsuccess = () => resolve(request.result)
    request.onerror = () =>
      reject(request.error ?? new Error('Could not open the claims'))
    request.onblocked = () =>
      reject(new Error('The claims database upgrade was blocked'))
  })
}

async function reserveIndexedDbClaim(
  eventKey: string,
  owner: string,
): Promise<ReservationResult> {
  const database = await openClaimsDatabase()
  return new Promise((resolve, reject) => {
    const transaction = database.transaction(CLAIM_STORE_NAME, 'readwrite')
    const store = transaction.objectStore(CLAIM_STORE_NAME)
    const request = store.get(eventKey)
    let result: ReservationResult = { state: 'claimed' }

    request.onsuccess = () => {
      const now = Date.now()
      const current = request.result as ClaimRecord | undefined
      if (current && current.expiresAt > now) {
        result =
          current.state === 'claimed'
            ? { state: 'claimed' }
            : { state: 'pending', expiresAt: current.expiresAt }
        return
      }
      store.put({
        eventKey,
        owner,
        state: 'pending',
        expiresAt: now + RESERVATION_LEASE_MS,
      } satisfies ClaimRecord)
      result = { state: 'reserved' }
    }
    transaction.oncomplete = () => {
      database.close()
      resolve(result)
    }
    transaction.onabort = () => {
      database.close()
      reject(transaction.error ?? new Error('Could not reserve the claim'))
    }
  })
}

async function settleIndexedDbClaim(
  eventKey: string,
  owner: string,
  done: boolean,
): Promise<void> {
  const database = await openClaimsDatabase()
  return new Promise((resolve, reject) => {
    const transaction = database.transaction(CLAIM_STORE_NAME, 'readwrite')
    const store = transaction.objectStore(CLAIM_STORE_NAME)
    const request = store.get(eventKey)

    request.onsuccess = () => {
      const current = request.result as ClaimRecord | undefined
      if (current?.state !== 'pending' || current.owner !== owner) return
      if (done) {
        store.put({
          eventKey,
          owner,
          state: 'claimed',
          expiresAt: Date.now() + CLAIM_MAX_AGE_MS,
        } satisfies ClaimRecord)
      } else {
        store.delete(eventKey)
      }
    }
    transaction.oncomplete = () => {
      database.close()
      resolve()
    }
    transaction.onabort = () => {
      database.close()
      reject(transaction.error ?? new Error('Could not settle the claim'))
    }
  })
}

function claimOwner(): string {
  if (
    typeof crypto !== 'undefined' &&
    typeof crypto.randomUUID === 'function'
  ) {
    return crypto.randomUUID()
  }
  return `${Date.now()}-${Math.random()}`
}

interface ClaimWaiter {
  close: () => void
  wait: (expiresAt: number) => Promise<void>
}

function createClaimWaiter(eventKey: string): ClaimWaiter {
  let channel: BroadcastChannel | undefined
  let wake: (() => void) | undefined
  try {
    if (typeof BroadcastChannel !== 'undefined') {
      channel = new BroadcastChannel(CLAIM_CHANNEL_NAME)
      channel.onmessage = (message) => {
        if (message.data === eventKey) wake?.()
      }
    }
  } catch {
    channel = undefined
  }

  return {
    close: () => channel?.close(),
    wait: (expiresAt) =>
      new Promise((resolve) => {
        let finished = false
        const finish = () => {
          if (finished) return
          finished = true
          clearTimeout(timer)
          wake = undefined
          resolve()
        }
        const timer = setTimeout(
          finish,
          Math.max(0, expiresAt - Date.now() + 25),
        )
        wake = finish
      }),
  }
}

function notifyClaimChanged(eventKey: string): void {
  if (typeof BroadcastChannel === 'undefined') return
  try {
    const channel = new BroadcastChannel(CLAIM_CHANNEL_NAME)
    channel.postMessage(eventKey)
    channel.close()
  } catch {
    /* lease expiry remains the wake-up fallback */
  }
}

async function withIndexedDbClaim(
  eventKey: string,
  act: () => Promise<boolean>,
): Promise<boolean> {
  if (hasActiveLocalClaim(eventKey)) return false
  const owner = claimOwner()
  const waiter = createClaimWaiter(eventKey)
  let reservation: ReservationResult
  try {
    reservation = await reserveIndexedDbClaim(eventKey, owner)
  } catch {
    waiter.close()
    // Twice is better than never.
    return act()
  }

  if (reservation.state === 'claimed') {
    waiter.close()
    return false
  }
  if (reservation.state === 'pending') {
    await waiter.wait(reservation.expiresAt)
    waiter.close()
    return withIndexedDbClaim(eventKey, act)
  }
  waiter.close()

  const done = await act()
  if (done) saveLocalClaim(eventKey)
  try {
    await settleIndexedDbClaim(eventKey, owner, done)
  } catch {
    /* best effort; contenders retry after the pending lease expires */
  } finally {
    notifyClaimChanged(eventKey)
  }
  return done
}

/**
 * Runs `act` in one window of this browser. It answers whether it did its
 * part: a window that could not, or closed meanwhile, leaves it to the next.
 */
export async function oncePerBrowser(
  eventKey: string,
  act: () => Promise<boolean>,
): Promise<boolean> {
  const locks =
    typeof navigator === 'undefined'
      ? undefined
      : (navigator as NavigatorWithLocks).locks
  if (!locks) return withIndexedDbClaim(eventKey, act)

  try {
    // Its own lock: one that waits for a click holds nothing else up.
    return await locks.request(`${LOCK_NAME}:${eventKey}`, async () => {
      if (hasActiveLocalClaim(eventKey)) return false
      const done = await act()
      if (done)
        await locks
          .request(CLAIMS_LOCK_NAME, () => saveLocalClaim(eventKey))
          // It is done: failing here must not do it again.
          .catch(() => saveLocalClaim(eventKey))
      return done
    })
  } catch {
    return withIndexedDbClaim(eventKey, act)
  }
}
