// What waits in the Console's Needs you to go live in an environment: a fix an agent finished, or commits of the
// person's that it checked. The control plane keeps it, with its words and its button; this page shows that same item, so
// the two never say different things of one fix. Without the control plane there is no item, and the page is as it was.
import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react'
import { sameCommit } from './commits'
import { hubOf } from './hub'
import type { Next } from './miniState'
import { EVENTS_FN, sendingTo } from './model'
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
  /** Of a closed one: a person's press put it live. Known only `away`, where the deployment takes its place. */
  pressed?: boolean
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
const GET = 'control-plane::attention::get'

/** The control plane closes an item at the press, before anything is sent, and opens it again when it is refused. */
const wasPressed = (host: Host, id: string) =>
  host.iii
    .call<{ state?: string; resolved_by?: { reason?: string } | null }>(GET, { item_id: id })
    // With a reason, it was closed by something else than its deploy: a check asked again, or nothing left to do.
    .then((now) => now?.state === 'resolved' && !now.resolved_by?.reason)
    .catch(() => false)

/** Calls `read` now, and each time Needs you changes. */
function useNeedsYou(host: Host, read: () => Promise<void>) {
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
}

/** An item of an agent that asks: a call it wants the person's OK for, in the words iii cloud has too, or a question. */
type Asking = Pick<Item, 'description' | 'created_at'> & {
  activity_id?: string | null
  kind: string
  call?: { words?: string | null; function_id?: string | null } | null
}

/** An approval as the question it is. One that the machine cut stays as it is. */
const questionOf = (call: Asking['call']) => {
  const words = call?.words ?? (call?.function_id ? `Call ${call.function_id}` : '')
  return !words || /[?…]$/.test(words) ? words : `${words}?`
}

/**
 * What the agent of a conversation asks the person now, in one line, as iii cloud says it: "Send your commit “…” to
 * GitHub and open its pull request?". Null: nothing, or the machine has no words for it.
 */
export function useAsked(host: Host, sessionId: string): string | null {
  const [asked, setAsked] = useState<string | null>(null)
  const last = useRef(0)
  const read = useCallback(async () => {
    const mine = ++last.current
    const answer = await host.iii.call<{ items?: Asking[] }>(LIST, { state: 'open', limit: 200 }).catch(() => null)
    if (mine !== last.current) return
    const [item] = (answer?.items ?? [])
      // An activity's id ends in the one of its session.
      .filter((i) => ['approval', 'question'].includes(i.kind) && i.activity_id?.endsWith(`:${sessionId}`))
      .sort((a, b) => (b.created_at ?? 0) - (a.created_at ?? 0))
    setAsked((item?.kind === 'approval' ? questionOf(item.call) : item?.description) || null)
  }, [host, sessionId])
  useNeedsYou(host, read)
  return asked
}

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
  status: Pick<Status, 'project' | 'deploys' | 'agent' | 'sending' | 'sending_deploys'>,
  envId: string | null | undefined,
  away = false,
): FixWaits | null {
  const [items, setItems] = useState<Item[]>([])
  const [said, setSaid] = useState<{ id: string; action: string; busy: boolean; problem?: string } | null>(null)
  const known = useRef<{ items: Item[]; read: number }>({ items: [], read: 0 })
  const asked = useRef(0)
  const read = useCallback(async () => {
    const mine = ++asked.current
    let next: Item[] = []
    try {
      const answer = await host.iii.call<{ items?: Item[] }>(LIST, { state: 'open', limit: 200 })
      const open = answer?.items?.filter(about) ?? []
      const left = known.current.items.filter((i) => !open.some((o) => o.id === i.id))
      const how = (i: Item) => (i.closed ? i.pressed : away && !reviews(i) && wasPressed(host, i.id))
      const closed = left.map(async (i) => ({ ...i, closed: true, pressed: (await how(i)) || undefined }))
      next = [...open, ...(await Promise.all(closed))]
    } catch {
      // No control plane on this machine, or it doesn't answer: nothing is said of what is not known.
    }
    // One that was asked before the last answered says nothing new.
    if (mine < known.current.read) return
    known.current = { items: next, read: mine }
    setItems(next)
  }, [host, away])
  useNeedsYou(host, read)
  // The item ends with the deployment, which this page may hear of first.
  const newest = status.deploys.find((d) => d.environment_id === envId)
  const at = `${status.agent?.state}:${newest?.id}:${newest?.outcome}`
  useEffect(() => void read(), [at, read])

  // The press closes the item, and the deployment comes a moment later: until then it is on its way (D-169).
  const sending = sendingTo(status, envId)
  const goes = (i: Item) =>
    i.pressed ||
    (said?.busy && said.action === 'deploy' && said.id === i.id) ||
    (!!sending && sameCommit(about(i)?.commit ?? '', sending))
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
