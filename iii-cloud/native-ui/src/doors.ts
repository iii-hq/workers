/** The one way from these screens to an environment's log, for whoever draws it. */

import type { Env } from './model/api'

/** Where in the log: a stretch of time, or one version from its build on. */
export interface LogPlace {
  from?: number
  to?: number
  deployment?: string
}

/** Opens the log. null: this app has no page for it yet, and then nothing here says it has. */
export const openLog = null as ((env: Env, place?: LogPlace) => void) | null
