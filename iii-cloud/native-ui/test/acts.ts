/** Who did what in a project, as iii cloud writes it down: a type, a sentence, and a page of fifty at a time. */
import { at, iso, type Json, MINUTE } from './world'

type By = 'Ana' | 'Leo' | 'Mira' | 'cloud' | `key ${string}`
export const wrote = (t: number, by: By, env: string | null, type: string, summary: string): Json => ({
  id: `act ${type} ${env} ${t}`,
  at: iso(t),
  actor:
    by === 'cloud'
      ? { type: 'system', id: null, name: 'iii cloud' }
      : by.startsWith('key ')
        ? { type: 'api_key', id: `key-${by.slice(4)}`, name: by.slice(4) }
        : { type: 'user', id: `user-${by.toLowerCase()}`, name: by },
  type,
  environment_id: env,
  summary,
})

/** Of courier: the newest first, with an echo of the job behind a click, as iii cloud has them. */
export const recorded = (): Json[] => [
  wrote(at(0, 13, 54), 'cloud', 'cour-prod', 'deployment.finish', 'Deployment 57 is ready.'),
  wrote(at(0, 13, 51), 'Leo', 'cour-prod', 'deployment.create', 'Started deployment 57 of c41d9e2.'),
  wrote(at(-1, 18, 31), 'cloud', 'cour-stg', 'environment.stopped', 'Stopped staging.'),
  wrote(at(-1, 18, 30), 'Leo', 'cour-stg', 'environment.stop', 'Stopping staging.'),
  wrote(at(-1, 17, 45), 'cloud', 'cour-prod', 'deployment.finish', 'Deployment 56 is ready.'),
  wrote(at(-1, 17, 42), 'Mira', 'cour-prod', 'deployment.create', 'Started deployment 56 of 3a90f61.'),
  wrote(at(-1, 15), 'Ana', 'cour-prod', 'config.apply', 'Applied config version 9.'),
  wrote(at(-1, 14, 58), 'Ana', 'cour-prod', 'config.draft_update', 'Edited the config draft: http (timeout_ms).'),
  wrote(at(-2, 11, 4), 'Ana', 'cour-prod', 'secret.set', 'Set the secret MAPS_KEY in production.'),
  wrote(at(-2, 11, 2), 'Ana', 'cour-prod', 'secret.set', 'Set the secret PUSH_KEY in production.'),
  wrote(at(-2, 11, 1), 'Ana', 'cour-prod', 'variable.set', 'Set the variable REGION in production.'),
  wrote(at(-3, 9, 30), 'key ci', 'cour-prod', 'group.restart', 'Restarted group app of production.'),
  wrote(at(-4, 16), 'Mira', 'cour-prod', 'domain.add', 'Added the domain go.courier.example to production.'),
]
/** So much was done before that it takes more than one page. */
export const olderActs = (n: number): Json[] =>
  Array.from({ length: n }, (_, i) =>
    wrote(
      at(-5, 12) - i * 40 * MINUTE,
      i % 3 ? 'Leo' : 'Mira',
      'cour-stg',
      'secret.set',
      `Set the secret KEY_${i} in staging.`,
    ),
  )
/** A page of fifty, as iii cloud answers it. */
export const pageOfActs = (all: readonly Json[], cursor: unknown, size = 50): Json => {
  const from = Number(cursor ?? 0)
  return { entries: all.slice(from, from + size), next_cursor: all.length > from + size ? String(from + size) : null }
}
