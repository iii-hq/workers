/**
 * The deployments of seven days, for the widget of the week. iii cloud is asked only about what this device doesn't
 * know yet: a deployment that is over never changes, so it is kept here, and an environment where nothing went up since
 * isn't asked at all.
 */

import { iii, type JsonObject } from '@iii-dev/native-ui'
import { type Env, obj, readDeployments, str } from './model/api'
import { askSince, joined, keptOf, newestOf, readKept, type Sent, sentOf, WEEK } from './model/week'
import { MINUTE, SECOND } from './model/words'
import { type Ask, cloud, envPath, sure } from './store'

const KEPT = 'week'
/** Twenty deployments each: more in a week than anybody reads one by one. */
const PAGES = 5
let kept: Promise<Record<string, Sent[]>> | null = null
/** What can't be read here is asked of iii cloud again. */
const keptHere = () => (kept ??= iii.storage.get(KEPT).then(readKept, () => readKept(null)))

let saving = false
/** What is read together is kept at once: each answer by itself would write down the week of all of them. */
function keep(all: Record<string, Sent[]>): void {
  if (saving) return
  saving = true
  setTimeout(() => {
    saving = false
    // The others' old ones go too, and an environment with none.
    const from = Date.now() - WEEK
    for (const [id, sent] of Object.entries(all)) if (!sent.some((s) => s.at >= from)) delete all[id]
    void iii.storage.set(KEPT, keptOf(all)).catch(() => undefined)
  }, SECOND)
}

/** `now`: the environment as the projects say it at the time of asking. */
export const sentAsk = (e: Env, now: () => Env): Ask<readonly Sent[]> => ({
  key: `sent ${e.id}`,
  every: 15 * MINUTE,
  run: async () => {
    const [all, from] = [await keptHere(), Date.now() - WEEK]
    const had = joined(all[e.id] ?? [], [], from)
    const since = askSince(had, newestOf(now()), from)
    if (since === null) return had
    const fresh: Sent[] = []
    let query: JsonObject = { since: new Date(since).toISOString() }
    for (let page = 0; page < PAGES; page++) {
      const answer = obj(await cloud(`${envPath(e)}/deployments`, query))
      fresh.push(...sure(readDeployments, answer).map(sentOf))
      const cursor = str(answer?.next_cursor)
      if (!cursor) break
      query = { ...query, cursor }
    }
    const next = joined(had, fresh, from)
    all[e.id] = next
    keep(all)
    return next
  },
})
