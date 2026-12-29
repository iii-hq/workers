/** Whose MCP Apps show in the chat (`harness::app::servers`, `harness::app::choose`). */

import { errorCode, errorMessage } from '@iii-dev/console-ui/format'

export type AppChoice = 'show' | 'dont_show'

export interface AppServerRow {
  server: string
  namespace: string
  /** Absent while the setting for all servers counts. */
  choice?: AppChoice
  /** Another server than the one the person knows stands behind the name. */
  changed: boolean
  /** Which server stands there now. A yes is sent with it. */
  identity?: string
}

export interface AppServers {
  all: AppChoice
  servers: AppServerRow[]
}

export const CHOICES = [
  { value: 'show' as const, label: 'Show', icon: false as const },
  { value: 'dont_show' as const, label: "Don't show", icon: false as const },
]
export const OWN_CHOICES = [{ value: 'all' as const, label: 'Like all servers', icon: false as const }, ...CHOICES]

/** This page's server among the harness's, and no other of its name: mcp-client's own namespace is the default one. */
export const appsRow = (known: AppServers, server: string): AppServerRow | undefined =>
  known.servers.find((row) => row.server === server && row.namespace === 'default')

/** Its apps would show, were it still the server the person knows. */
export const waitsForAYes = (known: AppServers, row: AppServerRow): boolean =>
  row.changed && (row.choice ?? known.all) === 'show'

/** The changed server the person is asked about: the first one the page showed, also when the rows are read again. A yes
 * is for that one, so the harness refuses it once yet another server stands there. */
export const askedAbout = (before: string | undefined, row: AppServerRow | undefined): string | undefined =>
  row?.changed ? (before ?? row.identity) : undefined

const NOBODY_KNOWS = "Nobody can say which server this is right now, so its apps can't show."

/** What the row says of its server. */
export function aboutRow(known: AppServers, row: AppServerRow): string {
  if (row.changed)
    return `Another server than the one you know stands behind ${row.server}. ${
      waitsForAYes(known, row) ? "Its apps don't show until you say so." : "Its apps don't show."
    }`
  if (!row.identity) return NOBODY_KNOWS
  return 'Some tools bring an app along. The chat shows a picture of it under the call.'
}

/** Why a choice wasn't saved, in the person's words. */
export function whyNot(error: unknown): string {
  const code = errorCode(error)
  if (code === 'changed_again')
    return 'Another server stands behind this name by now. Choose again if you want its apps to show.'
  if (code === 'unread') return NOBODY_KNOWS
  return errorMessage(error)
}

/** What the harness will answer to a choice, shown until it does. */
export function choiceOf(
  known: AppServers,
  choice: AppChoice | null,
  of: { server?: string; namespace?: string },
): AppServers {
  if (of.server === undefined) return { ...known, all: choice ?? 'show' }
  return {
    ...known,
    servers: known.servers.map((row) => {
      if (row.server !== of.server || row.namespace !== of.namespace) return row
      const { choice: _, ...rest } = row
      // A yes is one for the server that stands there now.
      return { ...rest, ...(choice ? { choice } : {}), changed: row.changed && choice !== 'show' }
    }),
  }
}
