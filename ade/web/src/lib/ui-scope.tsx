import { createContext, type ReactNode, useContext } from 'react'

const ExtensionScopeContext = createContext<string | undefined>(undefined)

export function ExtensionScopeProvider({
  scope,
  children,
}: {
  scope: string
  children: ReactNode
}) {
  return (
    <ExtensionScopeContext.Provider value={scope}>
      {children}
    </ExtensionScopeContext.Provider>
  )
}

/** The console's own piece inside a worker's part: what it opens elsewhere on
 *  the page keeps the console's styles. */
export function ConsoleScope({ children }: { children: ReactNode }) {
  return (
    <ExtensionScopeContext.Provider value={undefined}>
      {children}
    </ExtensionScopeContext.Provider>
  )
}

export function useExtensionScope(): string | undefined {
  return useContext(ExtensionScopeContext)
}

/**
 * Portalled shared UI remains under the worker's CSS scope. `display:
 * contents` keeps the wrapper out of positioning and layout while preserving
 * descendant selectors generated for `[data-iii-ui="worker"]`.
 */
export function PortalScope({ children }: { children: ReactNode }) {
  const scope = useExtensionScope()
  if (!scope) return children
  return (
    <div data-iii-ui={scope} style={{ display: 'contents' }}>
      {children}
    </div>
  )
}
