import { createContext, useContext } from 'react'

/** The screens of a chat that say what already runs without asking, for the
 *  mode menu to open. The chat owns them: a menu closes, they stay. */
export interface PermissionScreens {
  /** Every "always" in force, each with a way to take it back. */
  openGrants?: () => void
  /** The folders the agent can use. */
  openFolders?: () => void
}

const NONE: PermissionScreens = {}

export const PermissionScreensContext = createContext<PermissionScreens>(NONE)

export function usePermissionScreens(): PermissionScreens {
  return useContext(PermissionScreensContext)
}
