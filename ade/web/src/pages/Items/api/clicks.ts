import { useQuery } from '@tanstack/react-query'
import { getIiiClient } from '@/lib/iii-client'

const CLICKS = '::items::clicks'
/** The worker reads its own record for this; it asks its service nothing. */
const AGAIN_MS = 30_000

/** A change that was made from these pages, without a word of what was written. */
export interface Click {
  account?: string
  at: string
  /** `failed`: refused, or no answer came. `sent`: nobody knows yet. */
  became: 'done' | 'failed' | 'sent'
  do: string
  id?: string
  label?: string
  scope?: string
}
export interface MadeClick extends Click {
  worker: string
}
export interface Clicks {
  /** The newest first. */
  clicks: MadeClick[]
  /** Until when a worker holds small changes back, after too many at once. */
  held: { worker: string; until: string }[]
  /** The workers that didn't answer. */
  away: string[]
  /** How many workers write their clicks down. */
  offered: number
}

interface Answer {
  worker: string
  clicks?: Click[]
  held_until?: string
}

async function readClicks(): Promise<Clicks> {
  const client = await getIiiClient()
  const found = await client.call<{ functions?: { function_id?: unknown }[] }>(
    'engine::functions::list',
    { search: CLICKS },
  )
  const workers = (found?.functions ?? []).flatMap(({ function_id: id }) =>
    typeof id === 'string' && id.endsWith(CLICKS)
      ? [id.slice(0, -CLICKS.length)]
      : [],
  )
  const away: string[] = []
  // Each for itself: one that is away hides nobody else's.
  const answers = await Promise.all(
    workers.map(async (worker): Promise<Answer> => {
      try {
        const answer = await client.call<Omit<Answer, 'worker'>>(
          `${worker}${CLICKS}`,
          {},
        )
        return { worker, ...answer }
      } catch {
        away.push(worker)
        return { worker }
      }
    }),
  )
  return {
    away: away.sort(),
    clicks: answers
      .flatMap(({ worker, clicks = [] }) =>
        clicks.map((click) => ({ ...click, worker })),
      )
      .sort((a, b) => b.at.localeCompare(a.at)),
    held: answers.flatMap(({ worker, held_until: until }) =>
      until ? [{ worker, until }] : [],
    ),
    offered: workers.length,
  }
}

/** What was changed from these pages, as the workers wrote it down. */
export function useClicks(visible: boolean) {
  return useQuery({
    queryKey: ['items', 'clicks'],
    queryFn: readClicks,
    enabled: visible,
    staleTime: AGAIN_MS / 2,
    refetchInterval: ({ state }) => (state.data?.offered ? AGAIN_MS : false),
  })
}
