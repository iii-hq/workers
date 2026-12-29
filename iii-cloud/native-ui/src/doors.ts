/** The one way from these screens to an environment's log, for whoever draws it. */

import { iii } from '@iii-dev/native-ui'
import type { Env } from './model/api'

/** Where in the log: a stretch of time, or one version from its build on. */
export interface LogPlace {
  from?: number
  to?: number
  deployment?: string
}

/** Opens the log. null would say that this app has no page for it, and then nothing here says it has. */
export const openLog = ((env, place) => void iii.nav.push('logs', { id: env.id, ...place })) as
  | ((env: Env, place?: LogPlace) => void)
  | null
