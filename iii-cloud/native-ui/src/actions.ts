/**
 * What a person does here. What changes production sends what was on the
 * screen: it is read again first, and when it moved meanwhile nothing is sent
 * and the screen says what moved.
 */

import { createSignal, iii, type JsonObject, untrack } from '@iii-dev/native-ui'
import { thisDevice } from './device'
import { type Hand, type Numbered, type Reach, sentSoFar } from './model/agents'
import {
  type Commit,
  type Deployment,
  type Env,
  iso,
  type Json,
  num,
  obj,
  type Project,
  readDeployment,
  readDeployments,
  str,
} from './model/api'
import { canCancel } from './model/deploys'
import { giveProduction } from './model/reach'
import { asksYes, type Review, yesTo } from './model/up'
import { type Back, movedOn, type Ready } from './model/versions'
import { called, cloneWhy, Refusal, why } from './model/words'
import { again, againEnv, answered, cloud, envPath, FN, sure, toast } from './store'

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
  /** `GET` is of what only a person may be given: it changes nothing. */
  method: 'POST' | 'PATCH' | 'DELETE' | 'GET' = 'POST',
  /** What was on the screen: iii cloud refuses it when that changed since. */
  match?: string | null,
  query?: JsonObject,
): Promise<unknown> {
  try {
    const answer = answered(
      await iii.call(
        FN.write,
        {
          method,
          path,
          ...(method === 'GET' ? {} : { idempotency_key: keyOf(change) }),
          ...(body ? { body } : {}),
          ...(match ? { if_match: match } : {}),
          ...(query ? { query } : {}),
        },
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
      const now = sure(readDeployments, await cloud(`${envPath(env)}/deployments`))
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
/** It has what it waited for: iii cloud says that it waits until it is sent again. */
export const nowHas = (d: Deployment, name: string): void => {
  setHad((all) => new Map(all).set(d.id, new Set([...(all.get(d.id) ?? []), name])))
}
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
      nowHas(d, name)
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
/** iii cloud makes nothing of a plan that isn't the one that was read. */
const planMoved = (e: unknown): boolean => (e as { code?: unknown } | null)?.code === 'CONFLICT'
/**
 * The same code again: a version that waited, now that it has what it waited
 * for (iii cloud never takes one up by itself), or one that never went live.
 * `review`: what was said of it on the screen, and the yes is to that only.
 * It is a new version: its id, `null` where iii cloud didn't say it, and
 * nothing at all where none was sent.
 */
export const sendAgain = (env: Env, seen: Deployment, review?: Review | null): Promise<{ id: string | null } | null> =>
  once(sendKey(env), async () => {
    const held = seen.status === 'needs_action'
    let sent = false
    try {
      const [newest] = sure(readDeployments, await cloud(`${envPath(env)}/deployments`))
      if (newest?.id !== seen.id || newest.status !== seen.status) {
        toast(
          newest?.id === seen.id
            ? `#${seen.number} doesn’t wait any more. Nothing was sent.`
            : `#${newest?.number} is newer than #${seen.number}. Nothing was sent.`,
          'error',
        )
        return null
      }
      sent = true
      const path = `${envPath(env)}/deployments`
      const made = readDeployment(
        await (held
          ? write(
              `send ${seen.id}`,
              path,
              { commit: seen.sha, ...yesTo(review ?? null) },
              'POST',
              review?.mark ?? undefined,
            )
          : write(`send ${seen.id}`, `${path}/${seen.id}/retry`)),
      )
      const what = !held
        ? `${called(env)} gets #${seen.number}’s ${seen.uploaded ? 'code' : 'commit'} again`
        : asksYes(review ?? null).length || seen.asks.some((a) => a.code !== 'SECRET_MISSING')
          ? 'You approved it'
          : 'It has what it waited for'
      toast(`${what}. It goes up as ${made ? `#${made.number}` : 'a new version'}`, 'success')
      return { id: made?.id ?? null }
    } catch (e) {
      toast(
        planMoved(e) && review
          ? `What it does in ${env.name} changed meanwhile. Nothing was sent.`
          : sent && isLost(e)
            ? `No answer about #${seen.number}. Look at the newest version before you try again.`
            : `Couldn’t send #${seen.number} again: ${why(e)}`,
        'error',
      )
      return null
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

/** Up to one commit; missing: up to what its environment runs. */
export const upKey = (r: Ready, upTo = r.from.current?.sha): string => `up ${r.from.id} ${r.to.id} ${upTo}`
/** What came of each way up asked for here: a pull request on GitHub, or why there is none. */
type Taken = { number: number; url: string } | { failed: string }
const [taken, setTaken] = createSignal<ReadonlyMap<string, Taken>>(new Map())
export const takenUp = (r: Ready, upTo?: string): Taken | undefined => taken().get(upKey(r, upTo))

/**
 * Opens the pull request, or finds the one already open. It takes the commits
 * that were on the screen: up to the one the person stopped at, or when the
 * branch went on since, up to the one its environment runs.
 */
export const takeUp = (r: Ready, commits: readonly Commit[] | null, upTo?: string): Promise<boolean | null> =>
  once(upKey(r, upTo), async () => {
    const keep = (t: Taken) => setTaken((all) => new Map(all).set(upKey(r, upTo), t))
    const sha = upTo ?? r.from.current?.sha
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

/**
 * Where both follow one branch there is no pull request: the commit itself is
 * sent. Only the plan that was on the screen, and only over what served then.
 */
export const sendUp = (way: Ready, sha: string, review: Review): Promise<string | null> =>
  once(upKey(way, sha), async () => {
    const [{ to }, path] = [way, `${envPath(way.to)}/deployments`]
    let sent = false
    try {
      const [newest] = sure(readDeployments, await cloud(path))
      if ((newest?.id ?? null) !== ((to.latest ?? to.current)?.id ?? null)) {
        toast(`${called(to)} got #${newest?.number} meanwhile. Nothing was sent.`, 'error')
        return null
      }
      sent = true
      const made = readDeployment(
        await write(`up ${to.id} ${sha}`, path, { commit: sha, ...yesTo(review) }, 'POST', review.mark ?? undefined),
      )
      toast(made ? `${called(to)} gets it as #${made.number}` : `${called(to)} gets it`, 'success')
      return made?.id ?? null
    } catch (e) {
      toast(
        planMoved(e)
          ? `What it does in ${to.name} changed meanwhile. Nothing was sent.`
          : sent && isLost(e)
            ? `No answer about it. Look at ${called(to)}’s newest version before you try again.`
            : `Couldn’t send it: ${why(e)}`,
        'error',
      )
      return null
    } finally {
      againEnv(to.id)
    }
  })

// ── A new project ───────────────────────────────────────────────────────────

export interface NewProject {
  teamId: string
  repositoryId: number
  /** `owner/name`. */
  repository: string
  file: string
  env: string
  production: boolean
}
export const newKey = (p: Pick<NewProject, 'repositoryId'>): string => `new ${p.repositoryId}`

/** Makes the project and its first environment, and runs nothing. The environment, or null and why was said. */
export const makeProject = (p: NewProject): Promise<{ project: string; env: string } | null> =>
  once(newKey(p), async () => {
    try {
      const made = obj(
        await write(
          `new ${p.teamId} ${p.repositoryId} ${p.file} ${p.env} ${p.production}`,
          `/teams/${p.teamId}/projects`,
          { repository_id: p.repositoryId, manifest: p.file, environment_name: p.env, production: p.production },
        ),
      )
      const [project, env] = [str(obj(made?.project)?.id), str(obj(made?.environment)?.id)]
      if (!project || !env) throw new Refusal('UNREADABLE', 'iii cloud gave no answer this version can read')
      return { project, env }
    } catch (e) {
      const code = (e as { code?: unknown }).code
      toast(
        isLost(e)
          ? `No answer about it. Look whether ${p.repository} is among your projects before you try again.`
          : code === 'PROJECT_NAME_TAKEN' || code === 'CONFLICT'
            ? `${p.repository} has a project in this team already`
            : `Couldn’t make the project: ${why(e)}`,
        'error',
      )
      return null
    } finally {
      again((k) => k.startsWith('summary') || k.startsWith('repos'))
    }
  })

// ── Agents ──────────────────────────────────────────────────────────────────

/** Opens a conversation in the app's own Chat. */
export async function openChat(session: string): Promise<void> {
  try {
    if (!(await iii.chat.open(session))) toast('This app has no Chat to open it in', 'error')
  } catch (e) {
    toast(`Couldn’t open the conversation: ${why(e)}`, 'error')
  }
}
/** Opens a new conversation with its first words written, for the person to send. Whether there was a Chat to do it. */
export const startChat = async (text: string): Promise<boolean> => {
  try {
    return await iii.chat.start(text)
  } catch {
    return false
  }
}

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

/** What came of handing it over. */
export interface Passed {
  id: string
  /** What to know before walking away: how far it really goes. */
  note: string | null
  /** No agent started by itself: the first words of the conversation the person opens. */
  draft: string | null
}
/** `busy`: an agent works there already, and this doesn't take its place. */
export interface NotPassed {
  failed: string
  busy: boolean
}
export type Handed = Passed | NotPassed | 'no folder'

export const handKey = (e: Pick<Env, 'id'>): string => `hand ${e.id}`

const sendReach = async (payload: Json) =>
  iii.call(FN.reach, { ...payload, ...(await thisDevice()) } as JsonObject, { timeoutMs: 30_000 })
const NOT_THERE =
  'No agent started by itself, and only one that does can act on production. Open a chat with this written in it: it prepares the fix, and production stays yours.'
const notGiven = (error: unknown): string =>
  isLost(error)
    ? 'It works on it. Nobody answered whether it may act on production: look at how far it goes.'
    : `It prepares the fix, and production stays yours: ${why(error)}.`

/**
 * Hands it over. Only finding out why needs none of the code: it is a
 * question, and an agent at work there already takes it. A fix is for a new
 * one, and what it may do goes with it.
 */
export const hand = (env: Env, problem: Problem, reach: Reach): Promise<Handed | null> =>
  once(handKey(env), async () => {
    const look = reach === 'look'
    // Its first line is what the hand-off is called.
    const text = `${problem.says}\n${called(env)}. ${look ? 'Find out why and tell me. Change nothing.' : 'Find out why and fix it.'}`
    const fixes = problem.failed ? 'deploy_fix' : 'live_fix'
    try {
      const made = obj(
        await iii.call(
          FN.handoff,
          {
            ...(await thisDevice()),
            kind: look ? 'ask' : fixes,
            environment_id: env.id,
            ...(problem.failed && problem.deployment ? { deployment_id: problem.deployment } : {}),
            intent: look ? 'investigate' : 'fix',
            ...(look ? {} : { reach }),
            // Said for a version that failed: the worker leaves that one as a draft otherwise.
            ...(fixes === 'deploy_fix' && !look ? { draft: false } : {}),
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
      const id = str(made?.id)
      if (!id) throw new Refusal('UNREADABLE', 'the worker gave no answer this version can read')
      const gives = reach === 'production'
      if (!str(made?.session_id)) {
        // The worker acts on production only through a chat it started, so one the person opens is never given that.
        const draft = [str(made?.marker), text].filter((x) => x).join('\n\n')
        return { id, note: gives ? NOT_THERE : str(made?.reach_note), draft }
      }
      if (!gives) return { id, note: str(made?.reach_note), draft: null }
      // It works already, and prepares until this second call gives it more.
      const { answer, refused } = await giveProduction(made, sendReach)
      return { id, note: refused ? notGiven(refused) : (str(answer?.note) ?? str(answer?.reach_note)), draft: null }
    } catch (e) {
      const code = (e as { code?: unknown }).code
      if (code === 'NO_FOLDER') return 'no folder'
      return {
        busy: code === 'AGENT_BUSY',
        failed:
          code === 'timeout'
            ? 'No answer. Look at the agents before you hand it over again'
            : `Couldn’t hand it over: ${why(e)}`,
      }
    } finally {
      again((k) => k.startsWith('handoffs') || k === 'look')
    }
  })

/** `status` says who may act on production, so it is read again too. */
const ofHand = (id: string) => again((k) => k === 'look' || k.startsWith('handoffs') || k.includes(id))

export const reachKey = (h: Hand): string => `reach ${h.handoff}`
const NOW: Record<Reach, string> = {
  look: 'It only reads from now on',
  prepare: 'It prepares, and production is yours',
  production: 'It may act on production now',
}
/** Says how far it goes from now on: what to know about that, where there is something, or why it goes as far as before. */
export const setReach = (h: Hand, reach: Reach): Promise<{ note: string | null } | null> =>
  once(reachKey(h), async () => {
    try {
      const said = obj(await sendReach({ handoff_id: h.handoff, reach }))
      const { answer, refused } =
        reach === 'production' ? await giveProduction(said, sendReach) : { answer: said, refused: null }
      if (refused) throw refused
      const note = str(answer?.note)
      if (!note) toast(NOW[reach], 'success')
      return { note }
    } catch (e) {
      return {
        note: isLost(e)
          ? 'Nobody answered. Look at how far it goes before you try again.'
          : `It goes as far as before: ${why(e)}.`,
      }
    } finally {
      ofHand(h.handoff)
    }
  })

export const stopKey = (h: Hand): string => `stop ${h.handoff}`
/** Stops it: at once, and saying what is out already. */
export const stopAgent = (h: Hand, numbered: Numbered): Promise<boolean | null> =>
  once(stopKey(h), async () => {
    try {
      await iii.call(FN.stop, { id: h.handoff }, { timeoutMs: 30_000 })
      const sent = sentSoFar(h, numbered) ?? (h.whole ? 'It had sent nothing' : 'What it had sent is in its work')
      toast(`Stopped. ${sent}`, 'success')
      return true
    } catch (e) {
      toast(`Couldn’t stop it: ${why(e)}`, 'error')
      return false
    } finally {
      ofHand(h.handoff)
    }
  })

/** Ends one that no agent took up. */
export const withdraw = (id: string): Promise<void> =>
  iii
    .call(FN.stop, { id }, { timeoutMs: 30_000 })
    .then(() => ofHand(id))
    .catch(() => undefined)

export const answerKey = (h: Hand): string => `answer ${h.handoff}`
/** One question's answer: what was picked, or the person's own words. */
export interface Answer {
  header: string
  picked: readonly string[]
  own: string
  several: boolean
}
export const sendAnswer = (h: Hand, ask: string, answers: readonly Answer[]): Promise<boolean | null> =>
  once(answerKey(h), async () => {
    try {
      await iii.call(
        FN.answer,
        {
          question_id: ask,
          handoff_id: h.handoff,
          answers: answers.map(({ header, picked, own, several }) => ({
            header,
            ...(several && picked.length ? { choices: [...picked] } : {}),
            ...(own ? { other: own } : several || !picked.length ? {} : { choice: picked[0] }),
          })),
        },
        { timeoutMs: 30_000 },
      )
      toast('It has your answer', 'success')
      return true
    } catch (e) {
      const closed = (e as { code?: unknown }).code === 'NOT_OPEN'
      toast(closed ? 'It doesn’t wait for that answer any more' : `Your answer didn’t get there: ${why(e)}`, 'error')
      return false
    } finally {
      ofHand(h.handoff)
    }
  })

// ── The code of a project ───────────────────────────────────────────────────

/** Beside the folders of the other projects, else in the home folder. */
export function suggestedPath(folders: readonly string[], repository: string): string {
  const name = repository.split('/').pop() ?? repository
  const parent = folders[0]?.split('/').slice(0, -1).join('/')
  return `${parent || '~'}/${name}`
}

/** Brings the code of a project here, or takes the folder that has it; the folder it is in, or why not. */
export async function clone(
  project: Pick<Project, 'id'>,
  repository: string,
  path: string,
): Promise<{ path: string; there: boolean } | { failed: string }> {
  try {
    // With its project, the folder is known as that project's from now on, and an agent can work on it.
    const asked = { repository, path, cloud_project_id: project.id }
    const answer = obj(await iii.call(FN.clone, asked, { timeoutMs: 120_000 }))
    return { path: str(answer?.path) ?? path, there: answer?.already_there === true }
  } catch (e) {
    if ((e as { code?: unknown }).code === 'timeout') {
      return { failed: 'It takes longer than two minutes. It may still be on its way: look in that folder in a while' }
    }
    return { failed: cloneWhy(e, repository, path) }
  }
}

// ── Signing in ──────────────────────────────────────────────────────────────

/** Asks for a code, a new one each time; it comes with the next reading, and the person types it in the browser. */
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

/** Opens an address: GitHub's, the page where a sign-in's code is typed, or a file asked for. Never another one of iii cloud's. */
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
