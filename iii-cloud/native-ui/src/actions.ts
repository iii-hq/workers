/**
 * What a person does here. What changes production sends what was on the
 * screen: it is read again first, and when it moved meanwhile nothing is sent
 * and the screen says what moved.
 */

import { createSignal, iii, type JsonObject, untrack } from '@iii-dev/native-ui'
import {
  type Agent,
  type Commit,
  type Deployment,
  type Env,
  iso,
  num,
  obj,
  readDeployment,
  readDeployments,
  str,
} from './model/api'
import { canCancel } from './model/deploys'
import { type Back, movedOn, type Ready } from './model/versions'
import { called, Refusal, why } from './model/words'
import { again, againEnv, answered, cloud, envPath, FN, toast } from './store'

// ── One at a time ───────────────────────────────────────────────────────────

const [busy, setBusy] = createSignal<ReadonlySet<string>>(new Set())
/** Whether an action is on its way: a second tap waits for the first. */
export const isBusy = (key: string): boolean => busy().has(key)

export async function once<T>(key: string, act: () => Promise<T>): Promise<T | null> {
  if (untrack(busy).has(key)) return null
  if (!iii.env.online) {
    toast('The engine isn’t connected', 'error')
    return null
  }
  setBusy((all) => new Set(all).add(key))
  try {
    return await act()
  } finally {
    setBusy((all) => {
      const next = new Set(all)
      next.delete(key)
      return next
    })
  }
}

/**
 * The key of a change, the same one until iii cloud said yes or no: asked
 * again after an answer that got lost, it is one change and not two.
 */
const keys = new Map<string, string>()
const keyOf = (change: string): string => {
  const known = keys.get(change)
  if (known) return known
  const fresh = `native-${Date.now()}-${Math.floor(Math.random() * 1e9)}`
  keys.set(change, fresh)
  return fresh
}
/** Whether it may have happened although nobody said so. */
export const isLost = (error: unknown): boolean => {
  const e = error as { code?: unknown; status?: unknown } | null
  return e?.code === 'timeout' || (typeof e?.status === 'number' && e.status >= 500)
}

export async function write(
  change: string,
  path: string,
  body?: JsonObject,
  method: 'POST' | 'PATCH' = 'POST',
): Promise<unknown> {
  try {
    const answer = answered(
      await iii.call(
        FN.write,
        { method, path, idempotency_key: keyOf(change), ...(body ? { body } : {}) },
        { timeoutMs: 30_000 },
      ),
    )
    keys.delete(change)
    return answer
  } catch (e) {
    if (!isLost(e)) keys.delete(change)
    throw e
  }
}

// ── Production ──────────────────────────────────────────────────────────────

export const backKey = (e: Env): string => `back ${e.id}`

/** Goes back to the version that was on the screen, when what served then still serves. */
export const goBack = (env: Env, seen: Back): Promise<boolean | null> =>
  once(backKey(env), async () => {
    const [to, from] = [`#${seen.target.number}`, `#${seen.serving.number}`]
    let sent = false
    try {
      const now = readDeployments(await cloud(`${envPath(env)}/deployments`))
      const moved = movedOn(seen, now)
      if (moved) {
        toast(`${moved}. Nothing was sent.`, 'error')
        againEnv(env.id)
        return false
      }
      sent = true
      await write(
        `rollback ${env.id} ${seen.target.id} ${seen.serving.id}`,
        `${envPath(env)}/deployments/${seen.target.id}/rollback`,
      )
      toast(`${to} is coming back. ${from} serves until it is live.`, 'success')
      againEnv(env.id)
      return true
    } catch (e) {
      toast(
        sent && isLost(e)
          ? `No answer about going back to ${to}. Look at what serves before you try again.`
          : `Couldn’t go back to ${to}: ${why(e)}`,
        'error',
      )
      againEnv(env.id)
      return false
    }
  })

export const startKey = (e: Env): string => `start ${e.id}`
/** Turns a stopped environment on, with the version it had. */
export const start = (env: Env): Promise<boolean | null> =>
  once(startKey(env), async () => {
    try {
      await write(`start ${env.id}`, `${envPath(env)}/machines/start`)
      toast(`${called(env)} is starting`, 'success')
      return true
    } catch (e) {
      toast(`Couldn’t start ${called(env)}: ${why(e)}`, 'error')
      return false
    } finally {
      againEnv(env.id)
    }
  })

// ── A version that waits ────────────────────────────────────────────────────

/** The names that got their value here, by the version that waited for them: names only. */
const [had, setHad] = createSignal<ReadonlyMap<string, ReadonlySet<string>>>(new Map())
const NONE: ReadonlySet<string> = new Set()
export const given = (d: Deployment): ReadonlySet<string> => had().get(d.id) ?? NONE

export const giveKey = (d: Deployment, name: string): string => `give ${d.id} ${name}`

/** Gives a secret its value, as the person typed it. Nothing said about it, not even a refusal, repeats the value. */
export const giveValue = (env: Env, d: Deployment, name: string, value: string): Promise<boolean | null> =>
  once(giveKey(d, name), async () => {
    const failed = (reason: string) =>
      toast(`${name} didn’t get its value: ${reason.includes(value) ? 'iii cloud didn’t take it' : reason}`, 'error')
    try {
      const said = obj(await iii.call(FN.provide, { environment_id: env.id, name, value }, { timeoutMs: 30_000 }))
      if (said?.state === 'failed' || said?.cloud === 'failed') {
        failed(
          why(new Refusal(str(obj(said.error)?.code) ?? '', str(obj(said.error)?.message) ?? 'no reason was given')),
        )
        return false
      }
      setHad((all) => new Map(all).set(d.id, new Set([...(all.get(d.id) ?? []), name])))
      toast(
        said?.local === 'no_folder'
          ? `${called(env)} has ${name} now. Only iii cloud: the project has no folder here`
          : `${called(env)} has ${name} now`,
        'success',
      )
      return true
    } catch (e) {
      failed((e as { code?: unknown } | null)?.code === 'timeout' ? 'nobody answered in time. Give it again' : why(e))
      return false
    } finally {
      againEnv(env.id)
    }
  })

export const sendKey = (e: Env): string => `send ${e.id}`
/**
 * The same code again: a version that waited, now that it has what it waited
 * for (iii cloud never takes one up by itself), or one that never went live.
 */
export const sendAgain = (env: Env, seen: Deployment): Promise<boolean | null> =>
  once(sendKey(env), async () => {
    const held = seen.status === 'needs_action'
    let sent = false
    try {
      const [newest] = readDeployments(await cloud(`${envPath(env)}/deployments`))
      if (newest?.id !== seen.id || newest.status !== seen.status) {
        toast(
          newest?.id === seen.id
            ? `#${seen.number} doesn’t wait any more. Nothing was sent.`
            : `#${newest?.number} is newer than #${seen.number}. Nothing was sent.`,
          'error',
        )
        return false
      }
      sent = true
      const path = `${envPath(env)}/deployments`
      await (held
        ? write(`send ${seen.id}`, path, { commit: seen.sha })
        : write(`send ${seen.id}`, `${path}/${seen.id}/retry`))
      toast(`${called(env)} gets #${seen.number}’s ${seen.uploaded ? 'code' : 'commit'} again`, 'success')
      return true
    } catch (e) {
      toast(
        sent && isLost(e)
          ? `No answer about #${seen.number}. Look at the newest version before you try again.`
          : `Couldn’t send #${seen.number} again: ${why(e)}`,
        'error',
      )
      return false
    } finally {
      againEnv(env.id)
    }
  })

export const cancelKey = (d: Deployment): string => `cancel ${d.id}`
/** Stops a version on its way; what serves goes on serving. */
export const cancel = (env: Env, seen: Deployment): Promise<boolean | null> =>
  once(cancelKey(seen), async () => {
    const path = `${envPath(env)}/deployments/${seen.id}`
    try {
      const now = readDeployment(await cloud(path))
      if (!now || !canCancel(now)) {
        toast(
          now?.current
            ? `#${seen.number} is live already. Nothing was sent.`
            : `#${seen.number} can’t be stopped any more. Nothing was sent.`,
          'error',
        )
        return false
      }
      await write(`cancel ${seen.id}`, `${path}/cancel`)
      toast(`#${seen.number} was canceled`, 'success')
      return true
    } catch (e) {
      toast(
        isLost(e)
          ? `No answer about #${seen.number}. Look at it before you try again.`
          : `Couldn’t cancel #${seen.number}: ${why(e)}`,
        'error',
      )
      return false
    } finally {
      againEnv(env.id)
    }
  })

// ── The way up ──────────────────────────────────────────────────────────────

/** The pull request from one environment's branch to production's, as GitHub's own page begins it. null: no repository, or one branch for both. */
export function pullRequest(ready: Ready): string | null {
  const { project, from, to } = ready
  if (!project.repository || !from.branch || !to.branch || from.branch === to.branch) return null
  const branch = (b: string) => b.split('/').map(encodeURIComponent).join('/')
  return `https://github.com/${project.repository}/compare/${branch(to.branch)}...${branch(from.branch)}`
}

export const upKey = (r: Ready): string => `up ${r.from.id} ${r.to.id} ${r.from.current?.sha}`
/** What came of each way up asked for here: a pull request on GitHub, or why there is none. */
type Taken = { number: number; url: string } | { failed: string }
const [taken, setTaken] = createSignal<ReadonlyMap<string, Taken>>(new Map())
export const takenUp = (r: Ready): Taken | undefined => taken().get(upKey(r))

/**
 * Opens the pull request, or finds the one already open. It takes the commits
 * that were on the screen: when the branch went on since, only up to the one
 * its environment runs.
 */
export const takeUp = (r: Ready, commits: readonly Commit[] | null): Promise<boolean | null> =>
  once(upKey(r), async () => {
    const keep = (t: Taken) => setTaken((all) => new Map(all).set(upKey(r), t))
    const sha = r.from.current?.sha
    const whole = !sha || commits?.[0]?.sha === sha
    try {
      const pr = obj(
        await iii.call(
          FN.promote,
          { from_environment_id: r.from.id, to_environment_id: r.to.id, ...(whole ? {} : { commit: sha }) },
          { timeoutMs: 120_000 },
        ),
      )
      const [number, url] = [num(pr?.number), str(pr?.url)]
      if (!number || !url?.startsWith('https://github.com/')) throw new Refusal('UNREADABLE', 'GitHub gave no address')
      keep({ number, url })
      toast(pr?.created === false ? `#${number} was open already` : `#${number} is open on GitHub`, 'success')
      return true
    } catch (e) {
      const lost = (e as { code?: unknown } | null)?.code === 'timeout'
      keep({
        failed: lost
          ? 'Nobody answered. Look at the pull requests on GitHub before you try again'
          : `It couldn’t be opened from here: ${why(e)}`,
      })
      return false
    }
  })

// ── Agents ──────────────────────────────────────────────────────────────────

export async function answer(agent: Agent): Promise<void> {
  if (!agent.session) return toast('Its conversation isn’t here yet', 'error')
  try {
    await iii.chat.open(agent.session)
  } catch (e) {
    toast(`Couldn’t open the conversation: ${why(e)}`, 'error')
  }
}

/** How far an agent may go: it reads, it prepares a fix, or it fixes production too. */
export type Reach = 'look' | 'prepare' | 'production'
export const isReach = (v: unknown): v is Reach => v === 'look' || v === 'prepare' || v === 'production'

/** What the person looks at when they hand it over. */
export interface Problem {
  from: number
  to: number
  /** What is wrong, in the words of the screen. */
  says: string
  deployment: string | null
  worker: string | null
  /** It is a version that never went live, and not something that breaks while it runs. */
  failed?: boolean
}

export const handKey = (e: Pick<Env, 'id'>): string => `hand ${e.id}`

export const hand = (env: Env, problem: Problem, reach: Reach): Promise<boolean | null> =>
  once(handKey(env), async () => {
    const text = `${called(env)}: ${problem.says}. ${
      reach === 'look' ? 'Find out why and tell me. Change nothing.' : 'Find out why and fix it.'
    }`
    try {
      const answer = obj(
        await iii.call(
          FN.handoff,
          {
            kind: problem.failed ? 'deploy_fix' : 'live_fix',
            environment_id: env.id,
            ...(problem.failed && problem.deployment ? { deployment_id: problem.deployment } : {}),
            intent: reach === 'look' ? 'ask' : 'fix',
            reach,
            text,
            moment: {
              from: iso(problem.from),
              to: iso(problem.to),
              ...(problem.deployment ? { deployment_id: problem.deployment } : {}),
              ...(problem.worker ? { worker: problem.worker } : {}),
            },
          },
          { timeoutMs: 60_000 },
        ),
      )
      const session = str(answer?.session_id)
      again((k) => k === 'handoffs' || k === 'look')
      if (session) await iii.chat.open(session)
      else await iii.chat.start([str(answer?.marker), text].filter((x) => x).join('\n\n'))
      return true
    } catch (e) {
      if ((e as { code?: unknown }).code === 'NO_FOLDER') {
        void iii.nav.push('code', { env: env.id, reach, problem: { ...problem } })
        return false
      }
      toast(`Couldn’t hand it over: ${why(e)}`, 'error')
      return false
    }
  })

// ── The code of a project ───────────────────────────────────────────────────

/** Beside the folders of the other projects, else in the home folder. */
export function suggestedPath(folders: readonly string[], repository: string): string {
  const name = repository.split('/').pop() ?? repository
  const parent = folders[0]?.split('/').slice(0, -1).join('/')
  return `${parent || '~'}/${name}`
}

/** Brings the code here; the folder it is in, or why not. */
export async function clone(repository: string, path: string): Promise<{ path: string } | { failed: string }> {
  try {
    const answer = obj(await iii.call(FN.clone, { repository, path }, { timeoutMs: 120_000 }))
    return { path: str(answer?.path) ?? path }
  } catch (e) {
    if ((e as { code?: unknown }).code === 'timeout') {
      return { failed: 'It takes longer than two minutes. It may still be on its way: look in that folder in a while' }
    }
    return { failed: why(e) }
  }
}

// ── Signing in ──────────────────────────────────────────────────────────────

/** Opens the browser's sign-in; the code to type there comes with the next reading. */
export const signIn = (): Promise<boolean | null> =>
  once('sign in', async () => {
    try {
      await iii.call(FN.connect, { method: 'browser' }, { timeoutMs: 30_000 })
      return true
    } catch (e) {
      toast(`Couldn’t sign in: ${why(e)}`, 'error')
      return false
    } finally {
      again((k) => k === 'look')
    }
  })

/** Opens an address: GitHub's, or the page where a sign-in's code is typed. Never another one of iii cloud's. */
export const openUrl = (url: string): void => void Promise.resolve(iii.openUrl(url)).catch(() => undefined)

/** One tap, and it is copied: as it reads, with nothing hidden in it. */
export async function copy(text: string, what = 'Copied'): Promise<void> {
  try {
    await iii.clipboard.writeText(text)
    toast(what)
  } catch (e) {
    toast(`Couldn’t copy it: ${why(e)}`, 'error')
  }
}
