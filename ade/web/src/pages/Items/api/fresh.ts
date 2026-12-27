import type { QueryClient, QueryKey } from '@tanstack/react-query'
import { hashKey } from '@tanstack/react-query'

/** The readings somebody asked for by hand. */
const wanted = new Set<string>()

/**
 * A reading that asks the service itself when somebody wanted that. A worker
 * otherwise answers with what it read a moment ago. The wish holds until it
 * is met: a reading can be broken off by the next one.
 */
export async function reading<Answer>(
  key: QueryKey,
  read: (how: { fresh?: true }) => Promise<Answer>,
): Promise<Answer> {
  const hash = hashKey(key)
  if (!wanted.has(hash)) return read({})
  const answer = await read({ fresh: true })
  wanted.delete(hash)
  return answer
}

/** The next reading of this one asks the service. */
export const wantFresh = (queryHash: string) => wanted.add(queryHash)

/** Reads again what is on the screen under a key, from the service itself. */
export async function lookAgain(
  queries: QueryClient,
  queryKey: QueryKey,
): Promise<void> {
  for (const query of queries
    .getQueryCache()
    .findAll({ queryKey, type: 'active' }))
    wantFresh(query.queryHash)
  await queries.invalidateQueries({ queryKey })
}
