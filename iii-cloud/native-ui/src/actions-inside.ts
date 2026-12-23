/**
 * What a person changes inside an environment: its values, and a restart so
 * that they are read. A value is given to the call and to nothing else: not
 * to a message, a key or a log, whatever comes of it.
 */

import { createSignal, iii, type JsonObject, type JsonValue } from '@iii-dev/native-ui'
import { isLost, once, openUrl, write } from './actions'
import { type Deployment, type Env, list, obj, readDeployment, readDeployments, rows, str, time } from './model/api'
import { type Config, draftMark, readConfig } from './model/config'
import { type Machine, type Machines, readMachines, sameMachines, sizeText } from './model/machines'
import {
  bodyOf,
  DOMAIN,
  type Domain,
  readDomain,
  readDomains,
  readSettings,
  type Settings,
  type Word,
  worthOf,
} from './model/settings'
import { type Login, linkOf, readStores, type Store } from './model/stores'
import { and, called, Refusal, why } from './model/words'
import { again, againEnv, cloud, envPath, sure, toast, type World } from './store'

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
  const all = sure((raw) => rows(obj(raw)?.variables, (v) => v), await cloud(`${envPath(env)}/variables`))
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

/** Sends what `act` sends once `moved` finds that nothing changed since the screen was drawn; then it is read again. */
const careful = (
  env: Env,
  key: string,
  moved: () => Promise<string | null | false | undefined>,
  act: () => Promise<unknown>,
  said: { done: string; lost: string; failed: string },
): Promise<boolean | null> =>
  once(key, async () => {
    let sent = false
    try {
      const reason = await moved()
      if (reason) {
        toast(`${reason}. Nothing was sent.`, 'error')
        return false
      }
      sent = true
      await act()
      toast(said.done, 'success')
      return true
    } catch (e) {
      toast(sent && isLost(e) ? said.lost : `${said.failed}: ${why(e)}`, 'error')
      return false
    } finally {
      again((k) => k.startsWith('setters'))
      againEnv(env.id)
    }
  })

/** Takes away what is still as it was on the screen; what is left of it is read again, never guessed. */
const takeOff = (
  env: Env,
  key: string,
  name: string,
  moved: () => Promise<boolean>,
  [path, query, mark]: readonly [string, JsonObject?, (number | null)?],
): Promise<boolean | null> =>
  careful(
    env,
    key,
    async () => (await moved()) && `Somebody changed ${name} meanwhile`,
    () => write(`take ${path} ${mark}`, `${envPath(env)}/${path}`, undefined, 'DELETE', null, query),
    {
      done: `${called(env)} has no ${name} any more`,
      lost: `No answer about ${name}. Look at whether it is there before you try again.`,
      failed: `${called(env)} keeps ${name}`,
    },
  )
export const takeValue = (env: Env, name: string, seen: Seen): Promise<boolean | null> =>
  takeOff(env, setKey(env, name), name, () => moved(env, name, seen), [
    `variables/${encodeURIComponent(name)}`,
    { confirm: name },
    seen.at,
  ])
export const takeDomain = (env: Env, d: Domain): Promise<boolean | null> =>
  takeOff(
    env,
    domainKey(env, d.host),
    d.host,
    async () =>
      !readDomains(await cloud(`${envPath(env)}/domains`))?.some((x) => x.id === d.id && x.status === d.status),
    [`domains/${d.id}`],
  )

export const restartKey = (env: Pick<Env, 'id'>, groups: readonly string[]): string =>
  `restart ${env.id} ${groups.join()}`
/** iii itself: no group of anybody's. */
export const ENGINE = 'iii'
/** Starts these groups again, when the version that was on the screen still serves. */
export const restart = (env: Env, groups: readonly string[]): Promise<boolean | null> => {
  const who = and(groups)
  return careful(
    env,
    restartKey(env, groups),
    async () => {
      const serves = str(obj(await cloud(`${envPath(env)}/machines`))?.current_deployment_id)
      return serves && serves !== env.current?.id && 'Another version went live meanwhile'
    },
    async () => {
      for (const g of groups)
        await write(
          `restart ${env.id} ${g}`,
          `${envPath(env)}/machines/${g === ENGINE ? 'engine' : `groups/${encodeURIComponent(g)}`}/restart`,
        )
    },
    {
      done: `${who} ${groups.length > 1 ? 'restart' : 'restarts'} on ${called(env)}`,
      lost: `No answer about ${who}. Look at its machines before you try again.`,
      failed: `Couldn’t restart ${who}`,
    },
  )
}

/** The machines of an environment change one thing at a time. */
export const machinesKey = (env: Pick<Env, 'id'>): string => `machines ${env.id}`
/** Changes a group that is still as it was on the screen. */
const regroup = (env: Env, seen: Machines, group: string, body: JsonObject, done: string): Promise<boolean | null> =>
  careful(
    env,
    machinesKey(env),
    async () => {
      const now = readMachines(await cloud(`${envPath(env)}/machines`))
      return (!now || !sameMachines(now, seen)) && 'Somebody changed its machines meanwhile'
    },
    () =>
      write(
        `group ${env.id} ${group} ${JSON.stringify(body)}`,
        `${envPath(env)}/machines/groups/${encodeURIComponent(group)}`,
        body,
        'PATCH',
        seen.version,
      ),
    { done, lost: 'No answer. Look at its size before you try again.', failed: 'Nothing changed' },
  )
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

// ── What it keeps ───────────────────────────────────────────────────────────

const storePath = (env: Env, s: Store): string => `${envPath(env)}/resources/${s.id}`
const againStore = (id: string): void => again((k) => k.includes(id))
/** An owner or an admin, in any environment: a file with everything in it, or a new password, is theirs. */
export function isAdmin(world: World, env: Pick<Env, 'teamId'>): boolean {
  const role = world.look().value?.teams.find((t) => t.id === env.teamId)?.role
  return !role || role === 'owner' || role === 'admin'
}

export const passwordKey = (s: Store, l: Login): string => `password ${s.id} ${l.id}`
/** Another password, when the one that was on the screen is still the one. */
export const changePassword = (env: Env, name: string, seen: Store, l: Login): Promise<boolean | null> =>
  careful(
    env,
    passwordKey(seen, l),
    async () => {
      const all = readStores(await cloud(`${envPath(env)}/resources`), env.id)
      const now = all?.find((s) => s.id === seen.id)?.logins.find((x) => x.alias === l.alias)
      return (
        (!now || now.id !== l.id || now.changed !== l.changed || now.turn) &&
        `Somebody changed ${name}’s password meanwhile`
      )
    },
    () =>
      write(
        `password ${env.id} ${seen.id} ${l.id} ${l.changed}`,
        `${storePath(env, seen)}/rotate-credentials`,
        l.id ? { credential_id: l.id } : undefined,
      ),
    {
      done: `${name} gets a new password. The old one works until everybody has it.`,
      lost: `No answer about ${name}’s password. Look at when it was changed before you try again.`,
      failed: `${name}’s password stays`,
    },
  )

/** One thing at a time about a store's file or copy. */
export const fileKey = (s: Store): string => `file ${s.id}`
const about = (s: Store, act: () => Promise<void>, failed: string): Promise<boolean | null> =>
  once(fileKey(s), async () => {
    try {
      await act()
      return true
    } catch (e) {
      toast(`${failed}: ${isLost(e) ? 'nobody answered in time' : why(e)}`, 'error')
      return false
    } finally {
      againStore(s.id)
    }
  })
export const askExport = (env: Env, s: Store, name: string): Promise<boolean | null> =>
  about(
    s,
    async () => {
      await write(`export ${env.id} ${s.id}`, `${storePath(env, s)}/exports`)
      toast(`${name} is being written to a file`, 'success')
    },
    `${name} isn’t exported`,
  )
export const dropExport = (env: Env, s: Store, id: string): Promise<boolean | null> =>
  about(
    s,
    async () => {
      await write(`drop ${id}`, `${storePath(env, s)}/exports/${id}`, undefined, 'DELETE')
      toast('The file is gone', 'success')
    },
    'The file is still there',
  )
/**
 * Opens the file. Its link opens everything the database has: only a person's own function is given one, and it goes
 * to the system and nowhere else.
 */
export const download = (env: Env, s: Store, id: string): Promise<boolean | null> =>
  about(
    s,
    async () => {
      const url = linkOf(await write(`open ${id}`, `${storePath(env, s)}/exports/${id}/download`, undefined, 'GET'))
      if (!url) throw new Refusal('UNREADABLE', 'iii cloud gave no link to it')
      openUrl(url)
    },
    'The file can’t be opened',
  )
export const copyNow = (env: Env, s: Store, name: string): Promise<boolean | null> =>
  about(
    s,
    async () => {
      const made = obj(await write(`copy ${env.id} ${s.id}`, `${storePath(env, s)}/backup`))
      if (made?.state === 'failed') throw new Refusal('FAILED', 'the copy failed')
      toast(`${name} is being copied`, 'success')
    },
    `${name} isn’t copied`,
  )

// ── How it is set ───────────────────────────────────────────────────────────

/** Its settings change one at a time, and it is stopped or sent again while none does. */
export const settingsKey = (env: Pick<Env, 'id'>): string => `settings ${env.id}`
/** The last thing changed from this screen, and all of it before: iii cloud doesn't keep what it was. */
const [last, setLast] = createSignal<{ id: string; word: Word; before: Settings } | null>(null)
export const lastChange = (env: Pick<Env, 'id'>) => (last()?.id === env.id ? last() : null)
/** `as`: with what goes with the word as it was then, when it is put back. */
export const saveSetting = async (
  env: Env,
  seen: Settings,
  word: Word,
  to: string | null,
  workers: readonly string[],
  as = seen,
): Promise<boolean | null> => {
  const body = bodyOf(as, word, to, workers)
  const done = await careful(
    env,
    settingsKey(env),
    async () => {
      const now = readSettings(await cloud(envPath(env)))
      const same =
        now && JSON.stringify(bodyOf(now, word, to, workers)) === JSON.stringify(bodyOf(seen, word, to, workers))
      return same && worthOf(now, word) === worthOf(seen, word) ? null : 'Somebody changed it meanwhile'
    },
    () => write(`setting ${env.id} ${JSON.stringify([worthOf(seen, word), body])}`, envPath(env), body, 'PATCH'),
    {
      done: word === 'name' ? 'It has another name now' : 'Saved. It counts from the next deploy on.',
      lost: 'No answer. Look at the sentence before you try again.',
      failed: 'It stays as it was',
    },
  )
  if (done) setLast(as === seen ? { id: env.id, word, before: seen } : null)
  return done
}
/** The code that serves once more, with what was set since: the version it makes, as `sendAgain` says it. */
export const deployAgain = async (env: Env, serves: Deployment): Promise<{ id: string | null } | null> => {
  let made: Deployment | null = null
  const done = await careful(
    env,
    settingsKey(env),
    async () => {
      const [newest] = sure(readDeployments, await cloud(`${envPath(env)}/deployments`))
      return newest?.id === serves.id ? null : `#${newest?.number ?? 0} is newer than #${serves.number}`
    },
    async () => {
      made = readDeployment(
        await write(`deploy ${env.id} ${serves.id}`, `${envPath(env)}/deployments`, { commit: serves.sha }),
      )
    },
    {
      get done() {
        const as = made ? `#${made.number}` : 'a new version'
        return `${called(env)} gets #${serves.number}’s commit again, with what was changed. It goes up as ${as}`
      },
      lost: 'No answer. Look at the newest version before you try again.',
      failed: `Couldn’t deploy to ${called(env)}`,
    },
  )
  return done ? { id: made ? (made as Deployment).id : null } : null
}
export const stop = (env: Env): Promise<boolean | null> =>
  careful(
    env,
    settingsKey(env),
    async () => {
      const now = readSettings(await cloud(envPath(env)))
      return now?.status === 'active' ? null : 'It doesn’t run any more'
    },
    () => write(`stop ${env.id} ${env.current?.id}`, `${envPath(env)}/machines/stop`),
    {
      done: `${called(env)} is stopping`,
      lost: 'No answer. Look at whether it runs before you try again.',
      failed: `${called(env)} goes on running`,
    },
  )

export const domainKey = (env: Pick<Env, 'id'>, host: string): string => `domain ${env.id} ${host}`
export const addDomain = (env: Env, host: string): Promise<boolean | null> =>
  once(domainKey(env, ''), async () => {
    try {
      await write(`domain ${env.id} ${host}`, `${envPath(env)}/domains`, { hostname: host })
      toast(`${host} waits for its records`, 'success')
      return true
    } catch (e) {
      toast(`${host} wasn’t added: ${isLost(e) ? 'nobody answered in time' : why(e)}`, 'error')
      return false
    } finally {
      againEnv(env.id)
    }
  })
export const checkDomain = (env: Env, d: Domain): Promise<boolean | null> =>
  once(domainKey(env, d.host), async () => {
    try {
      const now = readDomain(await write(`check ${d.id} ${Date.now()}`, `${envPath(env)}/domains/${d.id}/check`))
      if (now) toast(`${d.host}: ${DOMAIN[now.status][0].toLowerCase()}`, now.status === 'failed' ? 'error' : 'info')
      return true
    } catch (e) {
      toast(`${d.host} couldn’t be checked: ${why(e)}`, 'error')
      return false
    } finally {
      againEnv(env.id)
    }
  })
