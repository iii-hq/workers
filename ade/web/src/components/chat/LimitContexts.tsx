import { type ReactNode, useMemo } from 'react'
import type { LockedAccount } from '@/lib/claude-accounts-words'
import {
  LastFailureContext,
  type LimitStands,
  LockedAccountContext,
} from '@/lib/limit-card'

/** What a transcript's cards have to know of the chat's account and its limit. */
export function LimitContexts({
  account,
  lastFailureId,
  stands,
  children,
}: {
  /** The account can't be changed here, and why. */
  account: LockedAccount
  /** The failure the chat ends with, and how its limit stands: null where the
   *  harness keeps no record of limits, and every card says what it always did. */
  lastFailureId: string | null
  stands: LimitStands | null
  children: ReactNode
}) {
  const lastFailure = useMemo(
    () => (stands ? { id: lastFailureId, stands } : null),
    [lastFailureId, stands],
  )
  return (
    <LockedAccountContext.Provider value={account}>
      <LastFailureContext.Provider value={lastFailure}>
        {children}
      </LastFailureContext.Provider>
    </LockedAccountContext.Provider>
  )
}
