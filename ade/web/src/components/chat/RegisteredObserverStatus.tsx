import { createContext, type ReactNode, useContext, useMemo } from 'react'
import type { SessionObserverInfo } from '@/lib/backend/observers'

interface RegisteredObserverSnapshot {
  loaded: boolean
  observersById: ReadonlyMap<string, SessionObserverInfo>
}

const RegisteredObserverStatusContext =
  createContext<RegisteredObserverSnapshot | null>(null)

export function RegisteredObserverStatusProvider({
  children,
  loaded,
  observersById,
}: RegisteredObserverSnapshot & { children: ReactNode }) {
  const value = useMemo(
    () => ({ loaded, observersById }),
    [loaded, observersById],
  )

  return (
    <RegisteredObserverStatusContext.Provider value={value}>
      {children}
    </RegisteredObserverStatusContext.Provider>
  )
}

/**
 * Whether an observer still listens. `unknown` outside a chat, and until the
 * chat's observers are read: nothing says then that it does.
 */
export function useRegisteredObserver(
  observerId: string,
): 'active' | 'ended' | 'unknown' {
  const snapshot = useContext(RegisteredObserverStatusContext)
  if (!snapshot?.loaded) return 'unknown'
  const observer = snapshot.observersById.get(observerId)
  return observer && observer.fired !== true ? 'active' : 'ended'
}
