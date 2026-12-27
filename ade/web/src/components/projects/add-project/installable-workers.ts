/**
 * Which workers the Workers page could add: the registry has them, and there
 * is a Compose daemon to add them.
 */
import { getIiiClient } from '@/lib/iii-client'
import { readRegistrySearch } from '@/lib/registry-search'

const ADD_WORKER = 'compose::add'
const TIMEOUT = { timeoutMs: 15_000 }

/** Those of `names` that can be added. One nobody can tell about is left out. */
export async function installableWorkers(
  names: readonly string[],
): Promise<ReadonlySet<string>> {
  const found = new Set<string>()
  try {
    // With the registry switched off nothing asks it by itself.
    if ((await readRegistrySearch()) !== 'automatic') return found
    const client = await getIiiClient()
    const { functions } = await client.call<{
      functions?: { function_id?: string }[]
    }>(
      'engine::functions::list',
      { prefix: ADD_WORKER, include_internal: true },
      TIMEOUT,
    )
    if (!functions?.some(({ function_id }) => function_id === ADD_WORKER))
      return found
    await Promise.all(
      names.map(async (name) => {
        const answer = await client
          .call<{ workers?: { name?: string }[] }>(
            'ade::compose::search',
            { query: name },
            TIMEOUT,
          )
          // One that fails says nothing about the others.
          .catch(() => null)
        if (answer?.workers?.some((worker) => worker.name === name))
          found.add(name)
      }),
    )
  } catch {
    // An offer that can't be checked isn't made.
  }
  return found
}
