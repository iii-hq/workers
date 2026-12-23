/**
 * What a person changes inside an environment: its values, and a restart so
 * that they are read. A value is given to the call and to nothing else: not
 * to a message, a key or a log, whatever comes of it.
 */

import { iii, type JsonObject, type JsonValue } from '@iii-dev/native-ui'
import { isLost, once, write } from './actions'
import { type Env, list, obj, str, time } from './model/api'
import { type Config, draftMark, readConfig } from './model/config'
import { type Machine, type Machines, readMachines, sameMachines, sizeText } from './model/machines'
import { and, called, Refusal, why } from './model/words'
import { again, againEnv, cloud, envPath, toast, type World } from './store'

export const SAVE = 'iii-cloud::values::save'
export const GENERATE = 'iii-cloud::secret::generate'

/** Where a value comes from: a person's own, another environment's, or nobody's: random, and seen by no one. */
export type Give = { how: 'typed'; value: string; secret: boolean } | { how: 'copy'; from: Env } | { how: 'random' }

/** How it stood on the screen. */
export interface Seen {
  set: boolean
  at: number | null
}

export const setKey = (env: Pick<Env, 'id'>, name: string): string => `set ${env.id} ${name}`

/** Whether it is no longer as it was on the screen: set at the same moment, or still by nobody. */
async function moved(env: Env, name: string, seen: Seen): Promise<boolean> {
  const all = list(obj(await cloud(`${envPath(env)}/variables`))?.variables).map(obj)
  const v = all.find((x) => str(x?.name) === name)
  const set = v?.status === 'set'
  return set !== seen.set || (set && time(v?.updated_at) !== seen.at)
}

export const give = (env: Env, name: string, seen: Seen, what: Give): Promise<boolean | null> =>
  once(setKey(env, name), async () => {
    const value = what.how === 'typed' ? what.value : ''
    const failed = (reason: string) => {
      const safe = value && reason.includes(value) ? 'iii cloud didn’t take it' : reason
      toast(`${called(env)} didn’t get ${name}: ${safe}`, 'error')
      return false
    }
    let sent = false
    try {
      if (await moved(env, name, seen)) {
        toast(`Somebody changed ${name} meanwhile. Nothing was sent.`, 'error')
        return false
      }
      sent = true
      if (what.how === 'random')
        await iii.call(
          GENERATE,
          { environment_id: env.id, name, ...(seen.set ? { replace: true } : {}) },
          { timeoutMs: 30_000 },
        )
      else {
        const item: JsonObject =
          what.how === 'copy'
            ? { from: 'copy', name, environment_id: what.from.id }
            : { from: 'typed', name, type: what.secret ? 'secret' : 'variable', value }
        const said = obj(await iii.call(SAVE, { environment_id: env.id, items: [item] }, { timeoutMs: 30_000 }))
        const result = obj(list(said?.results)[0])
        if (result?.ok !== true) {
          const error = obj(result?.error)
          return failed(why(new Refusal(str(error?.code) ?? '', str(error?.message) ?? 'no reason was given')))
        }
      }
      toast(`${called(env)} has ${name} now`, 'success')
      return true
    } catch (e) {
      return failed(
        sent && isLost(e) ? 'nobody answered in time. Look at when it was set before you give it again' : why(e),
      )
    } finally {
      again((k) => k.startsWith('setters'))
      againEnv(env.id)
    }
  })

export const restartKey = (env: Pick<Env, 'id'>, groups: readonly string[]): string =>
  `restart ${env.id} ${groups.join()}`
/** iii itself: no group of anybody's. */
export const ENGINE = 'iii'
/** Starts these groups again, when the version that was on the screen still serves. */
export const restart = (env: Env, groups: readonly string[]): Promise<boolean | null> =>
  once(restartKey(env, groups), async () => {
    let sent = false
    const who = and(groups)
    try {
      const serves = str(obj(await cloud(`${envPath(env)}/machines`))?.current_deployment_id)
      if (serves && serves !== env.current?.id) {
        toast('Another version went live meanwhile. Nothing was sent.', 'error')
        return false
      }
      sent = true
      for (const g of groups)
        await write(
          `restart ${env.id} ${g}`,
          `${envPath(env)}/machines/${g === ENGINE ? 'engine' : `groups/${encodeURIComponent(g)}`}/restart`,
        )
      toast(`${who} ${groups.length > 1 ? 'restart' : 'restarts'} on ${called(env)}`, 'success')
      return true
    } catch (e) {
      toast(
        sent && isLost(e)
          ? `No answer about ${who}. Look at its machines before you try again.`
          : `Couldn’t restart ${who}: ${why(e)}`,
        'error',
      )
      return false
    } finally {
      again((k) => k.startsWith('setters'))
      againEnv(env.id)
    }
  })

/** The machines of an environment change one thing at a time. */
export const machinesKey = (env: Pick<Env, 'id'>): string => `machines ${env.id}`
/** Changes a group that is still as it was on the screen. */
const regroup = (env: Env, seen: Machines, group: string, body: JsonObject, done: string): Promise<boolean | null> =>
  once(machinesKey(env), async () => {
    let sent = false
    try {
      const now = readMachines(await cloud(`${envPath(env)}/machines`))
      if (!now || !sameMachines(now, seen)) {
        toast('Somebody changed its machines meanwhile. Nothing was sent.', 'error')
        return false
      }
      sent = true
      await write(
        `group ${env.id} ${group} ${JSON.stringify(body)}`,
        `${envPath(env)}/machines/groups/${encodeURIComponent(group)}`,
        body,
        'PATCH',
        seen.version,
      )
      toast(done, 'success')
      return true
    } catch (e) {
      toast(
        sent && isLost(e) ? 'No answer. Look at its size before you try again.' : `Nothing changed: ${why(e)}`,
        'error',
      )
      return false
    } finally {
      againEnv(env.id)
    }
  })
/** Another size for a group: what serves takes it at once. */
export const resize = (env: Env, seen: Machines, m: Machine, size: string): Promise<boolean | null> =>
  regroup(env, seen, m.name, { size }, `${m.title} gets ${sizeText(size)} on ${called(env)}`)
/** A worker in another group, from the next deploy on. */
export const moveWorker = (env: Env, seen: Machines, worker: string, to: Machine): Promise<boolean | null> =>
  regroup(
    env,
    seen,
    to.name,
    { workers: [...to.saved, worker] },
    `${worker} is in ${to.title} from the next deploy of ${called(env)} on`,
  )

/** Whether this person's part in the team lets them change it; a part nobody says is let through, and iii cloud answers. */
export function mayChange(world: World, env: Pick<Env, 'teamId' | 'production'>): boolean {
  const role = world.look().value?.teams.find((t) => t.id === env.teamId)?.role
  return !role || (env.production ? role === 'owner' || role === 'admin' : role !== 'viewer')
}

/** What the workers are told, and its versions, once more; what a version changed never changes. */
export const againConfig = (envId: string): void => again((k) => k.startsWith('config') && k.includes(envId))
/** What the workers are told changes one thing at a time. */
export const configKey = (env: Pick<Env, 'id'>): string => `config ${env.id}`
async function configured(env: Env, path: string, body: JsonObject, method: 'POST' | 'PATCH'): Promise<void> {
  try {
    // The same change asked again is the same; another value is another change.
    await write(`config ${env.id} ${path} ${JSON.stringify(body)}`, `${envPath(env)}/config/${path}`, body, method)
  } finally {
    againConfig(env.id)
  }
}
/** Changes the draft, which nothing reads until it is applied; null: back to where the value came from. */
export const setDraft = (env: Env, workers: Record<string, Record<string, JsonValue>>): Promise<boolean | null> =>
  once(configKey(env), async () => {
    try {
      await configured(env, 'draft', { workers }, 'PATCH')
      return true
    } catch (e) {
      toast(`The draft stays as it was: ${why(e)}`, 'error')
      return false
    }
  })
/** Applies the draft that was on the screen, or goes back to a version, when nobody changed anything meanwhile. */
export const applyConfig = (env: Env, seen: Config, back: number | null): Promise<boolean | null> =>
  once(configKey(env), async () => {
    let sent = false
    try {
      const now = readConfig(await cloud(`${envPath(env)}/config`))
      if (!now || (back === null ? draftMark(now) !== draftMark(seen) : now.version !== seen.version)) {
        againConfig(env.id)
        toast('Somebody changed it meanwhile. Nothing was sent.', 'error')
        return false
      }
      sent = true
      await configured(
        env,
        back === null ? 'apply' : `versions/${back}/restore`,
        { expected_version: seen.version },
        'POST',
      )
      toast(
        back === null ? `${called(env)} takes the changes` : `${called(env)} goes back to version ${back}`,
        'success',
      )
      return true
    } catch (e) {
      toast(
        sent && isLost(e)
          ? 'No answer. Look at which version is in use before you try again.'
          : `Nothing changed: ${why(e)}`,
        'error',
      )
      return false
    }
  })
