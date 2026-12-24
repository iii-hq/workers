/**
 * What a person does here. What changes production sends what was on the
 * screen: it is read again first, and when it moved meanwhile nothing is sent
 * and the screen says what moved.
 */

import { createSignal, iii, type JsonObject } from '@iii-dev/native-ui'
import { type Came, change, type Find, isBusy, isDone, named, waitsFor } from './change'
import { thisDevice } from './device'
import { type Hand, isOpen, type Numbered, type Reach, readFeed, sentSoFar, toldText } from './model/agents'
import {
  type Act,
  type Commit,
  type Deployment,
  type Env,
  iso,
  type Json,
  list,
  num,
  obj,
  type Project,
  readActivity,
  readDeployment,
  readDeployments,
  readHandoffs,
  readLook,
  readNames,
  rows,
  str,
} from './model/api'
import { HANDOFF, lasts, Meanwhile, VALUE } from './model/became'
import { asksMore, canCancel } from './model/deploys'
import { giveProduction } from './model/reach'
import { asksYes, isSame, type Review, yesTo } from './model/up'
import { type Back, movedOn, type Ready } from './model/versions'
import { called, cloneWhy, MINUTE, Refusal, why } from './model/words'
import { again, againEnv, ask, cloud, envPath, FN, isMine, readNow, sure, toast } from './store'

export { isBusy, waitsFor }

// ── What a reading shows of a change ────────────────────────────────────────

type Place = Pick<Env, 'id' | 'teamId' | 'projectId'>
const newestOf = async (env: Place) => readNow(readDeployments, `${envPath(env)}/deployments`)
/** One version by itself; null: iii cloud has it no more. */
const versionNow = async (env: Env, id: string): Promise<Deployment | null> => {
  try {
    return readDeployment(await cloud(`${envPath(env)}/deployments/${id}`))
  } catch (e) {
    if (e instanceof Refusal && e.status === 404) return null
    throw e
  }
}
/** The first of these that whoever is signed in here made, else the one that somebody else did. */
export function madeBy(
  all: readonly Deployment[],
  says: (theirs: Deployment) => string,
): Deployment | Meanwhile | false {
  const theirs = all[all.length - 1]
  return all.filter((d) => isMine(d.by, d.byKey !== null)).pop() ?? (theirs ? new Meanwhile(says(theirs)) : false)
}
/** What a new version is known by: it came after that one, with this commit or as the way back to that version. Of sent code nobody can say which it is. */
interface Made {
  after: number
  sha?: string | null
  back?: string | null
}
const madeOf = async (
  env: Place,
  { after, sha, back }: Made,
  says: (theirs: Deployment) => string,
): Promise<Deployment | Meanwhile | false | null> =>
  sha || back
    ? madeBy(
        (await newestOf(env)).filter(
          (d) => d.number > after && (back ? d.rollbackOf === back : isSame(d.sha, sha ?? null)),
        ),
        says,
      )
    : null
/** The version that came after that one with the same commit: the one that was asked for. */
export const comes = (env: Env, after: number, sha: string | null) => ({
  look: () =>
    // A push brings one too, and nobody sent that.
    madeOf(env, { after, sha }, (d) => `${called(env)} got that commit meanwhile, as #${d.number}`),
  find: () => findIn(env, { after, sha }),
})
/** Where, and what tells it: all that this device keeps to look for it by. */
const findIn = ({ id, teamId, projectId }: Place, by: object): Find =>
  ({ env: { id, teamId, projectId }, ...by }) as unknown as Find
/** How what was asked before this script started again is looked for. */
export const lookFor = (raw: Find, on: string): (() => Promise<unknown>) => {
  const o = obj(raw)
  const env = obj(o?.env) as unknown as Place
  const says = `Somebody else did it${on && ` on ${on}`} meanwhile`
  const [types, before] = [list(o?.types).flatMap((x) => str(x) ?? []), o?.before]
  if (types.length) {
    const ids = Array.isArray(before) ? new Set(before.flatMap((x) => str(x) ?? [])) : null
    return () => traceOf(env, types, str(o?.named) ?? '', ids).left(says)
  }
  const by = { after: num(o?.after) ?? 0, sha: str(o?.sha), back: str(o?.back) }
  return () => madeOf(env, by, (d) => `${says}, as #${d.number}`)
}

/**
 * iii cloud writes each change down in the same step as it takes it. Of what
 * shows late or nowhere else that says whether it was taken, and of all that
 * two may change at once whose it was: an entry that wasn't there before it was
 * asked for. `types`: each whole, or the word before its dot.
 */
export function traceOf(env: Place, types: readonly string[], named = '', before: ReadonlySet<string> | null = null) {
  const path = `/teams/${env.teamId}/projects/${env.projectId}/activity`
  // A name is a whole word of it: `MAPS_KEY` is no `MAPS`.
  const isOf = (a: Act) =>
    a.environmentId === env.id && ` ${a.summary.replace(/[.,:]?(\s|$)/g, ' ')}`.includes(named && ` ${named} `)
  const read = async () => {
    const all = types.map(async (type) =>
      (await readNow(readActivity, path, { environment: env.id, type })).filter((a) =>
        `${a.type}.`.startsWith(`${type}.`),
      ),
    )
    return (await Promise.all(all)).flat().filter(isOf)
  }
  /** Whose: theirs only where none of it is mine; null: nobody can tell. */
  const whose = async (): Promise<'mine' | 'theirs' | 'none' | null> => {
    const was = before
    if (!was) return null
    const since = (await read()).filter((a) => !was.has(a.id))
    return !since.length ? 'none' : since.some((a) => isMine(a.person, a.by === 'key')) ? 'mine' : 'theirs'
  }
  return {
    /** Never in the way of the change itself: without it nobody can tell later, and that is said. */
    before: async () => {
      before = await read().then(
        (all) => new Set(all.map((a) => a.id)),
        () => null,
      )
    },
    /** The same once this script starts again. */
    find: () => findIn(env, { types, named, before: before && [...before] }),
    /** Of what shows nowhere else. */
    left: async (theirs: string): Promise<true | false | null | Meanwhile> => {
      const who = await whose()
      return who === 'theirs' ? new Meanwhile(theirs) : who && who === 'mine'
    },
    /** Of what is as it was asked for: whether that is this one's doing. */
    did: async (theirs: string): Promise<true | Meanwhile> =>
      (await whose().catch(() => null)) === 'theirs' ? new Meanwhile(theirs) : true,
  }
}
/** Under what iii cloud writes a value down: a secret, or one the team may read. */
export const VALUES = ['secret', 'variable']
const yes = async (came: Promise<Came<unknown> | null>): Promise<boolean> => isDone(await came)

// ── Production ──────────────────────────────────────────────────────────────

/** One name for all that makes a new version of an environment: iii cloud makes every one it is asked for, in turn, and an older wish that comes last would win. */
export const versionKey = (e: Pick<Env, 'id'>): string => `version ${e.id}`
export const backKey = (e: Env): string => `back ${e.id}`

/** Goes back to the version that was on the screen, when what served then still serves. */
export const goBack = (env: Env, seen: Back): Promise<boolean> => {
  const [to, from] = [`#${seen.target.number}`, `#${seen.serving.number}`]
  let newest = 0
  return yes(
    change({
      key: backKey(env),
      alone: versionKey(env),
      on: called(env),
      about: `going back to ${to}`,
      not: `Couldn’t go back to ${to}`,
      moved: async () => {
        const now = await newestOf(env)
        newest = now[0]?.number ?? 0
        const listed = now.some((d) => d.id === seen.target.id)
        return movedOn(seen, now, listed ? null : await versionNow(env, seen.target.id))
      },
      send: (write) =>
        write(
          `rollback ${env.id} ${seen.target.id} ${seen.serving.id}`,
          `${envPath(env)}/deployments/${seen.target.id}/rollback`,
        ),
      done: () => `${to} is coming back. ${from} serves until it is live.`,
      look: () =>
        madeOf(
          env,
          { after: newest, back: seen.target.id },
          (d) => `Somebody else went back to ${to} on ${called(env)} meanwhile, as #${d.number}`,
        ),
      find: () => findIn(env, { after: newest, back: seen.target.id }),
      read: () => againEnv(env.id),
    }),
  )
}

export const startKey = (e: Env): string => `start ${e.id}`
/** Turns a stopped environment on, with the version it had. */
export const start = (env: Env): Promise<boolean> => {
  const trace = traceOf(env, ['environment.start'])
  return yes(
    change({
      key: startKey(env),
      on: called(env),
      about: `starting ${called(env)}`,
      not: `Couldn’t start ${called(env)}`,
      moved: () => trace.before().then(() => null),
      send: (write) => write(`start ${env.id}`, `${envPath(env)}/machines/start`),
      done: () => `${called(env)} is starting`,
      look: () => trace.left(`Somebody else started ${called(env)} meanwhile`),
      find: trace.find,
      read: () => againEnv(env.id),
    }),
  )
}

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

/** Whether iii cloud has a value under that name now. */
const isSet = async (env: Env, name: string): Promise<boolean> =>
  (await readNow(readNames, `${envPath(env)}/variables`)).some((v) => v.name === name && v.status === 'set')
/** What was typed is kept nowhere, so nobody can say whether two tries were the same. */
export const EITHER = 'It is from one of your tries: give it once more if they weren’t the same'
/** Gives a secret its value, as the person typed it. Nothing said about it, not even a refusal, repeats the value. */
export const giveValue = async (env: Env, d: Deployment, name: string, value: string): Promise<boolean> => {
  const trace = traceOf(env, VALUES, name)
  const came = await change({
    key: giveKey(d, name),
    what: giveKey(d, name),
    on: called(env),
    about: name,
    blind: true,
    not: `${name} didn’t get its value`,
    hide: value,
    moved: () => trace.before().then(() => null),
    send: async () => {
      const said = obj(await ask(FN.provide, { environment_id: env.id, name, value }))
      if (said?.state === 'failed' || said?.cloud === 'failed') throw refusalOf(said.error)
      return said
    },
    done: (said) =>
      said?.local === 'no_folder'
        ? `${called(env)} has ${name} now. Only iii cloud: the project has no folder here`
        : `${called(env)} has ${name} now`,
    either: EITHER,
    sure: lasts(VALUE),
    look: async (): Promise<Json | false | Meanwhile> => {
      if (!(await isSet(env, name))) return false
      const did = await trace.did(`Somebody else gave ${called(env)} its ${name} meanwhile`)
      return did === true ? {} : did
    },
    read: () => againEnv(env.id),
  })
  if (came?.is === 'done') nowHas(d, name)
  if (came?.is === 'not_known') void came.later.then((x) => isDone(x) && nowHas(d, name))
  return isDone(came)
}
/** What a function says of a thing it couldn't do, among others it did. */
export const refusalOf = (raw: unknown): Refusal => {
  const e = obj(raw)
  return new Refusal(str(e?.code) ?? '', str(e?.message) ?? 'no reason was given', num(e?.status) ?? 0)
}

export const sendKey = (e: Env): string => `send ${e.id}`
/**
 * The same code again: a version that waited, now that it has what it waited
 * for (iii cloud never takes one up by itself), or one that never went live.
 * `review`: what was said of it on the screen, and the yes is to that only.
 * It is a new version: its id, `null` where iii cloud didn't say it, and
 * nothing at all where none was sent.
 */
export const sendAgain = async (
  env: Env,
  seen: Deployment,
  review?: Review | null,
): Promise<{ id: string | null } | null> => {
  const held = seen.status === 'needs_action'
  const path = `${envPath(env)}/deployments`
  // Said as it was sent: a yes only where one went with it, to what the screen said of it.
  const what = !held
    ? `${called(env)} gets #${seen.number}’s ${seen.uploaded ? 'code' : 'commit'} again`
    : asksYes(review ?? null).length
      ? 'You approved it'
      : asksMore(seen)
        ? 'It was sent again'
        : 'It has what it waited for'
  const came = await change({
    key: sendKey(env),
    alone: versionKey(env),
    on: called(env),
    about: `sending #${seen.number} again`,
    not: `Couldn’t send #${seen.number} again`,
    moved: async () => {
      const [newest] = await newestOf(env)
      if (newest?.id !== seen.id) return `#${newest?.number} is newer than #${seen.number}`
      return newest.status !== seen.status && `#${seen.number} doesn’t wait any more`
    },
    send: async (write) =>
      readDeployment(
        await (held
          ? write(
              `send ${seen.id}`,
              path,
              { commit: seen.sha, ...yesTo(review ?? null) },
              'POST',
              review?.mark ?? undefined,
            )
          : write(`send ${seen.id}`, `${path}/${seen.id}/retry`)),
      ),
    done: (made) => `${what}. It goes up as ${made ? `#${made.number}` : 'a new version'}`,
    refused: (code) => review && planMoved(code, env),
    ...comes(env, seen.number, seen.sha),
    read: () => againEnv(env.id),
  })
  return came?.is === 'done' ? { id: came.gave?.id ?? null } : null
}
/** iii cloud makes nothing of a plan that isn't the one that was read. */
const planMoved = (code: string, env: Env) =>
  code === 'CONFLICT' && `What it does in ${env.name} changed meanwhile. Nothing was sent.`

export const cancelKey = (d: Deployment): string => `cancel ${d.id}`
/** Stops a version on its way; what serves goes on serving. */
export const cancel = (env: Env, seen: Deployment): Promise<boolean> => {
  const path = `${envPath(env)}/deployments/${seen.id}`
  const trace = traceOf(env, ['deployment.cancel'], String(seen.number))
  return yes(
    change<unknown>({
      key: cancelKey(seen),
      on: called(env),
      about: `canceling #${seen.number}`,
      not: `Couldn’t cancel #${seen.number}`,
      moved: async () => {
        const [raw] = await Promise.all([cloud(path), trace.before()])
        const now = readDeployment(raw)
        if (now && canCancel(now)) return null
        return now?.current ? `#${seen.number} is live already` : `#${seen.number} can’t be stopped any more`
      },
      send: (write) => write(`cancel ${seen.id}`, `${path}/cancel`),
      done: () => `#${seen.number} was canceled`,
      look: async () =>
        readDeployment(await cloud(path))?.status === 'canceled' &&
        trace.did(`Somebody else canceled #${seen.number} of ${called(env)} meanwhile`),
      find: trace.find,
      read: () => againEnv(env.id),
    }),
  )
}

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
 * that were on the screen: up to the one the person stopped at, else up to the
 * one its environment runs. It always says which: the branch may go on meanwhile.
 */
export const takeUp = async (r: Ready, commits: readonly Commit[] | null, upTo?: string): Promise<boolean> => {
  const keep = (t: Taken) => setTaken((all) => new Map(all).set(upKey(r, upTo), t))
  const commit = upTo ?? r.from.current?.sha ?? commits?.[0]?.sha
  const came = await change({
    key: upKey(r, upTo),
    on: r.project.name,
    about: 'the pull request',
    not: 'It couldn’t be opened from here',
    see: 'the pull requests on GitHub',
    own: 'all',
    send: async () => {
      const asked = { from_environment_id: r.from.id, to_environment_id: r.to.id, ...(commit ? { commit } : {}) }
      const pr = obj(await ask(FN.promote, asked, 120))
      const [number, url] = [num(pr?.number), str(pr?.url)]
      if (!number || !url?.startsWith('https://github.com/')) throw new Refusal('UNREADABLE', 'GitHub gave no address')
      return { number, url, already: pr?.created === false }
    },
    done: ({ number, already }) => (already ? `#${number} was open already` : `#${number} is open on GitHub`),
  })
  if (came?.is === 'done') {
    keep(came.gave)
    toast(named(r.project.name, came.says), 'success')
  } else if (came) keep({ failed: came.says })
  return isDone(came)
}

/**
 * Where both follow one branch there is no pull request: the commit itself is
 * sent. Only the plan that was on the screen, and only over what served then.
 */
export const sendUp = async (way: Ready, sha: string, review: Review): Promise<string | null> => {
  const { to } = way
  const seen = to.latest ?? to.current
  const came = await change({
    key: upKey(way, sha),
    alone: versionKey(to),
    on: called(to),
    about: `sending ${sha.slice(0, 7)} to ${called(to)}`,
    not: 'Couldn’t send it',
    moved: async () => {
      const [newest] = await newestOf(to)
      return (newest?.id ?? null) !== (seen?.id ?? null) && `${called(to)} got #${newest?.number} meanwhile`
    },
    send: async (write) =>
      readDeployment(
        await write(
          `up ${to.id} ${sha}`,
          `${envPath(to)}/deployments`,
          { commit: sha, ...yesTo(review) },
          'POST',
          review.mark ?? undefined,
        ),
      ),
    done: (made) => (made ? `${called(to)} gets it as #${made.number}` : `${called(to)} gets it`),
    refused: (code) => planMoved(code, to),
    ...comes(to, seen?.number ?? 0, sha),
    read: () => againEnv(to.id),
  })
  return came?.is === 'done' ? (came.gave?.id ?? null) : null
}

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

export interface Begun {
  project: string
  env: string
}
/** Makes the project and its first environment, and runs nothing. */
export const makeProject = (p: NewProject): Promise<Came<Begun> | null> => {
  const madeOf = (project: unknown, env: unknown): Begun | null => {
    const [a, b] = [str(obj(project)?.id), str(obj(env)?.id)]
    return a && b ? { project: a, env: b } : null
  }
  return change({
    key: newKey(p),
    on: p.repository,
    about: `the project of ${p.repository}`,
    not: 'Couldn’t make the project',
    own: 'done',
    send: async (write) => {
      const made = obj(
        await write(
          `new ${p.teamId} ${p.repositoryId} ${p.file} ${p.env} ${p.production}`,
          `/teams/${p.teamId}/projects`,
          { repository_id: p.repositoryId, manifest: p.file, environment_name: p.env, production: p.production },
        ),
      )
      const ids = madeOf(made?.project, made?.environment)
      if (!ids) throw new Refusal('UNREADABLE', 'iii cloud gave no answer this version can read')
      return ids
    },
    done: () => `${p.repository} is a project now`,
    refused: (code) =>
      (code === 'PROJECT_NAME_TAKEN' || code === 'CONFLICT') && `${p.repository} has a project in this team already`,
    look: async () => {
      const all = await readNow((raw) => rows(obj(raw)?.projects, (x) => x), `/teams/${p.teamId}/projects/summary`, {
        period: '24h',
      })
      const mine = all.find((x) => obj(x?.repository)?.full_name === p.repository)
      return (
        madeOf(
          mine,
          list(mine?.environments).find((e) => obj(e)?.name === p.env),
        ) ?? (mine ? null : false)
      )
    },
    read: () => again((k) => k.startsWith('summary') || k.startsWith('repos')),
  })
}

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
  /** Where nobody knows: whether an agent has it after all, once a reading shows it. */
  later?: Promise<Came<unknown> | null>
}
export type Handed = Passed | NotPassed | 'no folder'

export const handKey = (e: Pick<Env, 'id'>): string => `hand ${e.id}`

const sendReach = async (payload: Json) => ask(FN.reach, { ...payload, ...(await thisDevice()) } as JsonObject)
const NOT_THERE =
  'No agent started by itself, and only one that does can act on production. Open a chat with this written in it: it prepares the fix, and production stays yours.'
/** Every hand-off there is, by a new reading. */
const handsNow = async () => sure(readHandoffs, await ask(FN.handoffs, {}))
/** Lets it act on production: what the worker says of that, or why it doesn't. */
const letIn = async (first: Json | null): Promise<Json | null> => {
  const { answer, refused } = await giveProduction(first, sendReach)
  if (refused) throw refused
  return answer
}

/**
 * Hands it over. Only finding out why needs none of the code: it is a
 * question, and an agent at work there already takes it. A fix is for a new
 * one, and what it may do goes with it.
 */
export const hand = async (env: Env, problem: Problem, reach: Reach): Promise<Handed | null> => {
  const look = reach === 'look'
  // Its first line is what the hand-off is called.
  const text = `${problem.says}\n${called(env)}. ${look ? 'Find out why and tell me. Change nothing.' : 'Find out why and fix it.'}`
  const fixes = problem.failed ? 'deploy_fix' : 'live_fix'
  let before: ReadonlySet<string> | null = null
  const came = await change<Json>({
    key: handKey(env),
    what: handKey(env),
    on: called(env),
    about: 'handing it over',
    not: 'Couldn’t hand it over',
    own: 'all',
    moved: async () => {
      before = await handsNow().then(
        (all) => new Set(all.map((h) => h.handoff)),
        () => null,
      )
      return null
    },
    send: async () => {
      const made = obj(
        await ask(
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
          60,
        ),
      )
      if (!str(made?.id)) throw new Refusal('UNREADABLE', 'the worker gave no answer this version can read')
      return made as Json
    },
    done: () =>
      `An agent works on ${called(env)}${reach === 'production' ? '. It prepares the fix, and production stays yours' : ''}`,
    sure: lasts(HANDOFF),
    look: async () => {
      const was = before
      const mine = was && (await handsNow()).find((h) => !was.has(h.handoff) && h.mine && h.environmentId === env.id)
      return mine ? { id: mine.handoff } : was && false
    },
    read: () => again((k) => k.startsWith('handoffs') || k === 'look'),
  })
  if (!came) return null
  if (came.is === 'refused') {
    const code = (came.error as { code?: unknown } | null)?.code
    return code === 'NO_FOLDER' ? 'no folder' : { busy: code === 'AGENT_BUSY', failed: came.says }
  }
  if (came.is === 'not_known') return { busy: false, failed: came.says, later: came.later }
  const [made, id] = [came.gave, str(came.gave.id) as string]
  const gives = reach === 'production'
  if (!str(made.session_id)) {
    // The worker acts on production only through a chat it started, so one the person opens is never given that.
    const draft = [str(made.marker), text].filter((x) => x).join('\n\n')
    return { id, note: gives ? NOT_THERE : str(made.reach_note), draft }
  }
  if (!gives) return { id, note: str(made.reach_note), draft: null }
  // It works already, and prepares until this second call gives it more.
  const given = await change({
    ...letting(id, null, called(env)),
    not: 'It prepares the fix, and production stays yours',
    send: () => letIn(made),
  })
  return {
    id,
    note:
      given?.is === 'done'
        ? (str(given.gave?.note) ?? str(given.gave?.reach_note))
        : given?.is === 'not_known'
          ? `It works on it. ${given.says}`
          : (given?.says ?? null),
    draft: null,
  }
}

/** `status` says who may act on production, so it is read again too. */
const ofHand = (id: string) => again((k) => k === 'look' || k.startsWith('handoffs') || k.includes(id))

export const reachKey = (h: Pick<Hand, 'handoff'>): string => `reach ${h.handoff}`
const NOW: Record<Reach, string> = {
  look: 'It only reads from now on',
  prepare: 'It prepares, and production is yours',
  production: 'It may act on production now',
}
/** Production given to one that hadn't it, or once more to one that had: `since`, when that was. */
const letting = (id: string, since: number | null, on: string | undefined) => ({
  on,
  key: reachKey({ handoff: id }),
  what: `reach ${id} production`,
  about: 'whether it may act on production',
  done: () => NOW.production,
  own: 'all' as const,
  look: async (): Promise<Json | false> => {
    const h = (await handsNow()).find((x) => x.handoff === id)
    return h?.reach === 'production' && (since === null || h.let?.at !== since) ? {} : false
  },
  read: () => ofHand(id),
})
/** Says how far it goes from now on. What the worker says of that is in the answer's `note`. */
export const setReach = (h: Hand, reach: Reach, on?: string): Promise<Came<Json | null> | null> => {
  const lets = letting(h.handoff, h.reach === 'production' ? (h.let?.at ?? null) : null, on)
  return change<Json | null>({
    ...lets,
    not: 'It goes as far as before',
    send: async () => {
      const said = obj(await sendReach({ handoff_id: h.handoff, reach }))
      return reach === 'production' ? letIn(said) : said
    },
    ...(reach === 'production'
      ? {}
      : {
          what: `reach ${h.handoff} ${reach}`,
          about: 'how far it may go',
          done: () => NOW[reach],
          look: async () => (await handsNow()).some((x) => x.handoff === h.handoff && x.reach === reach) && {},
        }),
  })
}

export const stopKey = (h: Hand): string => `stop ${h.handoff}`
/** Stops it: at once, and saying what is out already. */
export const stopAgent = (h: Hand, numbered: Numbered, on?: string): Promise<boolean> =>
  yes(
    change<unknown>({
      key: stopKey(h),
      what: stopKey(h),
      on,
      about: 'stopping it',
      not: 'Couldn’t stop it',
      send: () => ask(FN.stop, { id: h.handoff }),
      done: () =>
        `Stopped. ${sentSoFar(h, numbered) ?? (h.whole ? 'It had sent nothing' : 'What it had sent is in its work')}`,
      look: async () => {
        const now = (await handsNow()).find((x) => x.handoff === h.handoff)
        if (now && isOpen(now)) return false
        return now?.state === 'done' ? new Meanwhile('It was done before it could be stopped') : true
      },
      read: () => ofHand(h.handoff),
    }),
  )

/** Ends one that no agent took up. */
export const withdraw = (id: string): Promise<void> =>
  ask(FN.stop, { id })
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
export const sendAnswer = (h: Hand, question: string, answers: readonly Answer[], on?: string): Promise<boolean> =>
  yes(
    change<unknown>({
      key: answerKey(h),
      what: `${answerKey(h)} ${question}`,
      on,
      about: 'your answer',
      not: 'Your answer didn’t get there',
      send: () =>
        ask(FN.answer, {
          question_id: question,
          handoff_id: h.handoff,
          answers: answers.map(({ header, picked, own, several }) => ({
            header,
            ...(several && picked.length ? { choices: [...picked] } : {}),
            ...(own ? { other: own } : several || !picked.length ? {} : { choice: picked[0] }),
          })),
        }),
      done: () => 'It has your answer',
      refused: (code) => code === 'NOT_OPEN' && 'It doesn’t wait for that answer any more',
      look: async () => {
        const feed = readFeed(await ask(FN.feed, { handoff_id: h.handoff }))
        if (!feed || feed.ask?.id === question) return feed && false
        // It is over: by this answer, by one at another place, or without any. An older worker doesn't say.
        const now = (await handsNow()).find((x) => x.handoff === h.handoff)?.answered
        if (!now?.question) return true
        if (now.question !== question) return new Meanwhile('It didn’t wait for that answer any more')
        const mine = answers.map((a) => ({ picked: a.several || !a.own ? a.picked : [], own_words: !!a.own }))
        return now.said === toldText(mine) || new Meanwhile(`It was answered ${now.said} meanwhile`)
      },
      read: () => ofHand(h.handoff),
    }),
  )

// ── The code of a project ───────────────────────────────────────────────────

/** Beside the folders of the other projects, else in the home folder. */
export function suggestedPath(folders: readonly string[], repository: string): string {
  const name = repository.split('/').pop() ?? repository
  const parent = folders[0]?.split('/').slice(0, -1).join('/')
  return `${parent || '~'}/${name}`
}

/** Git gives it so long, and then stops it. */
const CLONE = 10 * MINUTE
export interface Brought {
  path: string
  /** The folder was here already. */
  there: boolean
}
/** Brings the code of a project here, or takes the folder that has it. */
export const clone = (project: Pick<Project, 'id'>, repository: string, path: string): Promise<Came<Brought> | null> =>
  change<Brought>({
    key: `clone ${project.id}`,
    what: `clone ${project.id}`,
    on: repository,
    about: `the code of ${repository}`,
    not: 'It didn’t come',
    own: 'all',
    send: async () => {
      // With its project, the folder is known as that project's from now on, and an agent can work on it.
      const asked = { repository, path, cloud_project_id: project.id }
      const answer = obj(await ask(FN.clone, asked, 120))
      return { path: str(answer?.path) ?? path, there: answer?.already_there === true }
    },
    done: (at) => `The code of ${repository} is in ${at.path}`,
    refused: (code, reason) => (code === 'CLONE_FAILED' ? cloneWhy(reason, repository, path) : reason),
    look: async () => {
      const look = readLook(await ask(FN.status, {}))
      const at = look.folders.find((f) => f.projectId === project.id)
      return at ? { path: at.path, there: false } : false
    },
    sure: CLONE + MINUTE,
    read: () => again((k) => k === 'look'),
  })

// ── Signing in ──────────────────────────────────────────────────────────────

/** Asks for a code, a new one each time; it comes with the next reading, and the person types it in the browser. */
export const signIn = (): Promise<boolean> =>
  yes(
    change({
      key: 'sign in',
      about: 'signing in',
      not: 'Couldn’t sign in',
      idle: true,
      own: 'done',
      send: () => ask(FN.connect, { method: 'browser' }),
      done: () => 'A code is on its way',
      read: () => again((k) => k === 'look'),
    }),
  )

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
