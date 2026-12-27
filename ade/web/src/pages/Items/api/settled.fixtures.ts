import type { QueryClient } from '@tanstack/react-query'
import { act } from 'react'

/**
 * Waits until nothing is read any more and all of it is drawn, however long
 * that takes. One reading can lead to the next, so it has to stay quiet for a
 * few turns. What `runAction` does isn't seen here: a test waits for its
 * outcome.
 */
export async function settled(queries: QueryClient): Promise<void> {
  for (let quiet = 0; quiet < 4; ) {
    await act(() => new Promise((done) => setTimeout(done)))
    quiet = queries.isFetching() + queries.isMutating() > 0 ? 0 : quiet + 1
  }
}
