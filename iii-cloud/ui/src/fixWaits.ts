// What waits in the Console's Needs you to go live in an environment: a fix an agent finished, or commits of the
// person's that it checked. The control plane keeps it, with its words and its button; this page shows that same item, so
// the two never say different things of one fix. Without the control plane there is no item, and the page is as it was.
import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useId, useMemo, useState } from 'react'
import { sameCommit } from './commits'
import { hubOf } from './hub'
import type { Next } from './miniState'
import { EVENTS_FN } from './model'
import type { Status } from './types'

/** An item of `control-plane::attention::list`, as much of it as is read here. */
type Item = {
  id: string
  title: string | null
  description: string | null
  subject?: { type: string; value: string } | null
  actions: { id: string; label: string; open?: { page_id: string; context?: unknown } | null }[]
  created_at: number | null
  /** Closed since this page read it: it is only said while its deploy goes. */
  closed?: boolean
}

export type FixWaits = {
  id: string
  title: string
  /** What deploying it does, or why the last try was refused. */
  detail: string
  /** The commit that is checked. */
  commit: string
  /** What it fixes: the id of a failed deployment, or something else ("errors", an incident). */
  about?: string
  /** The one thing to do: "Deploy the fix", "Deploy", "Ask to check it again". Null: nothing can be done from here. */
  next: Next | null
  /** `next` puts it live. */
  deploys: boolean
  /** It was pressed, here or elsewhere, and its deployment isn't there yet: nothing offers it again meanwhile. */
  going: boolean
}

const LIST = 'control-plane::attention::list'
const RESPOND = 'control-plane::attention::respond'

/** Its button leads to the review on the page of iii cloud. */
const reviews = (item: Item) => item.actions.some((a) => a.open)

/** The environment and the commit an item is about; null for any other item. */
function about(item: Item): { environment: string; commit: string; about?: string } | null {
  if (item.subject?.type !== 'fix') return null
  try {
    const of = JSON.parse(item.subject.value) as { environment?: string; commit?: string; about?: string }
    return of.environment ? { environment: of.environment, commit: of.commit ?? '', about: of.about } : null
  } catch {
    return null
  }
}

/**
 * The newest one that waits for environment `envId`; null when none does. `away`: asked from outside the page of iii
 * cloud, which has its review and the button for it already; elsewhere the button goes there.
 */
export function useFixWaits(
  host: Host,
  status: Pick<Status, 'deploys' | 'agent' | 'sending'>,
  envId: string | null | undefined,
  away = false,
): FixWaits | null {
  const [items, setItems] = useState<Item[]>([])
  const [said, setSaid] = useState<{ id: string; action: string; busy: boolean; problem?: string } | null>(null)
  const read = useCallback(
    () =>
      host.iii
        .call<{ items?: Item[] }>(LIST, { state: 'open', limit: 200 })
        .then((answer) => {
          const open = answer?.items?.filter(about) ?? []
          setItems((had) => [
            ...open,
            ...had.filter((i) => !open.some((o) => o.id === i.id)).map((i) => ({ ...i, closed: true })),
          ])
        })
        // No control plane on this machine, or it doesn't answer: nothing is said of what is not known.
        .catch(() => setItems([])),
    [host],
  )
  const fn = `${EVENTS_FN}-fix-${useId()}`
  useEffect(() => {
    void read()
    const off = host.iii.on(fn, () => void read())
    const unobserve = host.iii.observe('control-plane::on-attention-required', `${fn}::${host.iii.browserId}`)
    return () => {
      unobserve()
      off()
    }
  }, [host, fn, read])
  // The item ends with the deployment, which this page may hear of first.
  const newest = status.deploys.find((d) => d.environment_id === envId)
  const at = `${status.agent?.state}:${newest?.id}:${newest?.outcome}`
  useEffect(() => void read(), [at, read])

  // The press closes the item, and the deployment comes a moment later: until then it is on its way (D-169).
  const goes = (i: Item) =>
    (said?.busy && said.action === 'deploy' && said.id === i.id) ||
    (!!status.sending && sameCommit(about(i)?.commit ?? '', status.sending))
  const item = items
    .filter((i) => about(i)?.environment === envId && (away || !reviews(i)) && (!i.closed || goes(i)))
    .sort((a, b) => (b.created_at ?? 0) - (a.created_at ?? 0))[0]
  const going = !!item && goes(item)
  const answer = useCallback(
    async (id: string, action: string) => {
      setSaid({ id, action, busy: true })
      let problem: string | undefined
      try {
        const out = await host.iii.call<{ status: string; message?: string }>(RESPOND, {
          item_id: id,
          action_id: action,
        })
        if (out?.status !== 'completed') problem = out?.message || 'It was not applied. Nothing changed.'
      } catch (e) {
        problem = errorMessage(e)
      }
      // The deployment, or the agent at work again, is on the page before the button is.
      await Promise.all([read(), hubOf(host).refresh(false)])
      setSaid({ id, action, busy: false, problem })
    },
    [host, read],
  )
  return useMemo(() => {
    if (!item) return null
    const first = item.actions.find((a) => a.id !== 'dismiss')
    const mine = said?.id === item.id ? said : null
    return {
      id: item.id,
      title: item.title ?? 'Fix ready',
      // A refusal rewrites the item's own words: what was answered is said only when it says something else.
      detail: mine?.problem && mine.problem !== item.description ? mine.problem : (item.description ?? ''),
      commit: about(item)?.commit ?? '',
      about: about(item)?.about,
      next: first
        ? {
            label: going ? 'Deploying…' : first.label,
            run: () =>
              first.open
                ? host.panels?.open({ pageId: first.open.page_id, context: (first.open.context ?? {}) as never })
                : void answer(item.id, first.id),
            busy: going || mine?.busy,
          }
        : null,
      deploys: first?.id === 'deploy',
      going,
    }
  }, [host, item, said, going, answer])
}

/** The check on screen is of the very commit that waits. */
export const isFixOf = (fix: FixWaits | null, commit: string | null | undefined) =>
  !!fix?.commit && !!commit && sameCommit(fix.commit, commit)
