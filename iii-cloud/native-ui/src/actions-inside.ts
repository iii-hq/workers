/**
 * What a person changes inside an environment: its values, and a restart so
 * that they are read. A value is given to the call and to nothing else: not
 * to a message, a key or a log, whatever comes of it.
 */

import { createSignal, type JsonObject, type JsonValue } from '@iii-dev/native-ui'
import { comes, EITHER, openUrl, refusalOf, traceOf, VALUES, versionKey } from './actions'
import { type Came, type Change, change, ended, isDone, type Write } from './change'
import {
  type Deployment,
  type Env,
  list,
  obj,
  readDeployment,
  readDeployments,
  readNames,
  str,
  time,
} from './model/api'
import { lasts, Meanwhile, VALUE } from './model/became'
import { type Config, draftMark, fieldsOf, readConfig, same } from './model/config'
import { type Machine, type Machines, readMachines, sameMachines, sizeText } from './model/machines'
import {
  bodyOf,
  DOMAIN,
  type Domain,
  isSameWorth,
  isText,
  readDomain,
  readDomains,
  readSettings,
  type Settings,
  type Word,
  worthOf,
} from './model/settings'
import { type Login, linkOf, readCopies, readExport, readStores, type Store } from './model/stores'
import { and, called, MINUTE, Refusal } from './model/words'
import { again, againEnv, ask, cloud, envPath, readNow, sure, toast, told, type World } from './store'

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
  const all = await readNow(readNames, `${envPath(env)}/variables`)
  const v = all.find((x) => x.name === name)
  const set = v?.status === 'set'
  return set !== seen.set || (set && time(v?.updated_at) !== seen.at)
}

/** A change of an environment: once it is over, who did what is read again too. */
const changes = async <T>(env: Env, c: Omit<Change<T>, 'read'>): Promise<Came<T> | null> =>
  change<T>({
    ...c,
    on: called(env),
    read: () => {
      again((k) => k.startsWith('setters'))
      againEnv(env.id)
    },
  })
const yes = async (came: Promise<Came<unknown> | null>): Promise<boolean> => isDone(await came)

export const give = (env: Env, name: string, seen: Seen, what: Give): Promise<boolean> => {
  const trace = traceOf(env, VALUES, name)
  return yes(
    changes<unknown>(env, {
      key: setKey(env, name),
      what: setKey(env, name),
      about: `${name} on ${called(env)}`,
      blind: true,
      not: `${called(env)} didn’t get ${name}`,
      hide: what.how === 'typed' ? what.value : undefined,
      moved: async () => {
        const [other] = await Promise.all([moved(env, name, seen), trace.before()])
        return other && `Somebody changed ${name} meanwhile`
      },
      send: async () => {
        if (what.how === 'random')
          return ask(GENERATE, { environment_id: env.id, name, ...(seen.set ? { replace: true } : {}) })
        const item: JsonObject =
          what.how === 'copy'
            ? { from: 'copy', name, environment_id: what.from.id }
            : { from: 'typed', name, type: what.secret ? 'secret' : 'variable', value: what.value }
        const said = obj(await ask(SAVE, { environment_id: env.id, items: [item] }))
        const result = obj(list(said?.results)[0])
        if (result?.ok !== true) throw refusalOf(result?.error)
        return said
      },
      done: () => `${called(env)} has ${name} now`,
      either: EITHER,
      sure: lasts(VALUE),
      look: async () =>
        (await moved(env, name, seen)) && trace.did(`Somebody else changed ${name} on ${called(env)} meanwhile`),
    }),
  )
}

/** Takes away what is still as it was on the screen; what is left of it is read again, never guessed. */
const takeOff = (
  env: Env,
  key: string,
  name: string,
  [path, query, mark]: readonly [string, JsonObject?, (number | null)?],
  /** As it was on the screen, not there any more, something else, or further on by itself. */
  now: () => Promise<'same' | 'gone' | 'other' | 'moved'>,
  /** Under what iii cloud writes it down. */
  types: readonly string[],
): Promise<boolean> => {
  const trace = traceOf(env, types, name)
  return yes(
    changes<unknown>(env, {
      key,
      about: `taking ${name} away`,
      not: `${called(env)} keeps ${name}`,
      moved: async () => {
        const [is] = await Promise.all([now(), trace.before()])
        if (is === 'gone') return `Somebody took ${name} away meanwhile`
        return is !== 'same' && `${is === 'other' ? `Somebody changed ${name}` : `${name} changed`} meanwhile`
      },
      send: (write) => write(`take ${path} ${mark}`, `${envPath(env)}/${path}`, undefined, 'DELETE', null, query),
      done: () => `${called(env)} has no ${name} any more`,
      look: async () => {
        const is = await now()
        if (is === 'gone') return trace.did(`Somebody else took ${name} away from ${called(env)} meanwhile`)
        return is === 'other' && new Meanwhile(`Somebody changed ${name} on ${called(env)} meanwhile`)
      },
      find: trace.find,
    }),
  )
}
export const takeValue = (env: Env, name: string, seen: Seen): Promise<boolean> =>
  takeOff(
    env,
    setKey(env, name),
    name,
    [`variables/${encodeURIComponent(name)}`, { confirm: name }, seen.at],
    async () => {
      if (!(await moved(env, name, seen))) return 'same'
      return (await moved(env, name, { set: false, at: null })) ? 'other' : 'gone'
    },
    VALUES,
  )
export const takeDomain = (env: Env, d: Domain): Promise<boolean> =>
  takeOff(
    env,
    domainKey(env, d.host),
    d.host,
    [`domains/${d.id}`],
    async () => {
      const all = await domainsNow(env)
      const now = all.find((x) => x.id === d.id)
      return !now ? 'gone' : now.status === d.status ? 'same' : 'moved'
    },
    ['domain.delete'],
  )
const domainsNow = async (env: Env) => sure(readDomains, await cloud(`${envPath(env)}/domains`))

export const restartKey = (env: Pick<Env, 'id'>, groups: readonly string[]): string =>
  `restart ${env.id} ${groups.join()}`
/** iii itself: no group of anybody's. */
export const ENGINE = 'iii'
/**
 * Starts these groups again, one after the other, while the version that was
 * on the screen serves. Where one doesn't, the ones after it aren't asked to,
 * and it is said which did.
 */
export const restart = async (env: Env, groups: readonly string[]): Promise<boolean> => {
  const does = (of: readonly string[]) => `${and(of)} ${of.length > 1 ? 'restart' : 'restarts'} on ${called(env)}`
  for (const [i, g] of groups.entries()) {
    const [had, rest] = [groups.slice(0, i), groups.slice(i + 1)]
    const trace = g === ENGINE ? traceOf(env, ['engine.restart']) : traceOf(env, ['group.restart'], g)
    const came = await changes(env, {
      key: restartKey(env, groups),
      alone: restartKey(env, [g]),
      about: `restarting ${g}`,
      not: `Couldn’t restart ${g}`,
      moved: async () => {
        const serves = str(obj(await cloud(`${envPath(env)}/machines`))?.current_deployment_id)
        if (serves && serves !== env.current?.id) return 'Another version went live meanwhile'
        return void (await trace.before())
      },
      send: (write) =>
        write(
          `restart ${env.id} ${g}`,
          `${envPath(env)}/machines/${g === ENGINE ? 'engine' : `groups/${encodeURIComponent(g)}`}/restart`,
        ),
      done: () => does([...had, g]),
      look: () => trace.left(`Somebody else restarted ${g} on ${called(env)} meanwhile`),
      find: trace.find,
      own: rest.length ? 'done' : undefined,
      among: (text) =>
        groups.length < 2
          ? text
          : [had.length ? `${does(had)}.` : '', ended(text), rest.length ? `Nothing was asked of ${and(rest)}.` : '']
              .filter((x) => x)
              .join(' '),
    })
    if (!isDone(came)) return false
  }
  return true
}

/** The machines of an environment change one thing at a time. */
export const machinesKey = (env: Pick<Env, 'id'>): string => `machines ${env.id}`
/** Changes a group that is still as it was on the screen. */
const regroup = (
  env: Env,
  seen: Machines,
  group: string,
  body: JsonObject,
  words: { about: string; not: string; done: string },
  /** Whether it is as it was asked for; else what is said of it, where it isn't as it was either. */
  is: (now: Machines) => boolean | string,
): Promise<boolean> => {
  const trace = traceOf(env, ['group.update'])
  const now = async () => sure(readMachines, await cloud(`${envPath(env)}/machines`))
  return yes(
    changes<unknown>(env, {
      key: machinesKey(env),
      blind: true,
      about: words.about,
      not: words.not,
      moved: async () => {
        const [is] = await Promise.all([now(), trace.before()])
        return !sameMachines(is, seen) && 'Somebody changed its machines meanwhile'
      },
      send: (write) =>
        write(
          `group ${env.id} ${group} ${JSON.stringify(body)}`,
          `${envPath(env)}/machines/groups/${encodeURIComponent(group)}`,
          body,
          'PATCH',
          seen.version,
        ),
      done: () => words.done,
      look: async () => {
        const as = is(await now())
        if (typeof as === 'string') return new Meanwhile(as)
        return as && trace.did(`Somebody else did it meanwhile: ${words.done}`)
      },
    }),
  )
}
/** Another size for a group: what serves takes it at once. */
export const resize = (env: Env, seen: Machines, m: Machine, size: string): Promise<boolean> =>
  regroup(
    env,
    seen,
    m.name,
    { size },
    {
      about: `the size of ${m.title}`,
      not: `${m.title} keeps its size`,
      done: `${m.title} gets ${sizeText(size)} on ${called(env)}`,
    },
    (now) => {
      const x = now.groups.find((g) => g.name === m.name)
      const is = x?.change?.to ?? x?.size
      if (!x) return `Somebody took ${m.title} away meanwhile`
      return is === size || (is !== m.size && `Somebody changed it meanwhile: ${m.title} has ${sizeText(is ?? '')} now`)
    },
  )
/** A worker in another group, from the next deploy on. */
export const moveWorker = (env: Env, seen: Machines, worker: string, to: Machine): Promise<boolean> =>
  regroup(
    env,
    seen,
    to.name,
    { workers: [...to.saved, worker] },
    {
      about: `moving ${worker}`,
      not: `${worker} stays where it is`,
      done: `${worker} is in ${to.title} from the next deploy of ${called(env)} on`,
    },
    (now) => {
      const of = (all: Machines) => all.groups.find((g) => g.saved.includes(worker))
      const is = of(now)
      if (is?.name === to.name || is?.name === of(seen)?.name) return is?.name === to.name
      return is
        ? `Somebody moved ${worker} meanwhile: it is in ${is.title} now`
        : `Somebody took ${worker} out meanwhile`
    },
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
const configured = async <T>(env: Env, c: Omit<Change<T>, 'key' | 'read'>): Promise<boolean> =>
  yes(change<T>({ ...c, on: called(env), key: configKey(env), read: () => againConfig(env.id) }))
const configNow = async (env: Env) => sure(readConfig, await cloud(`${envPath(env)}/config`))
/** The same change asked again is the same; another value is another change. */
const configure = (write: Write, env: Env, path: string, body: JsonObject, method: 'POST' | 'PATCH') =>
  write(`config ${env.id} ${path} ${JSON.stringify(body)}`, `${envPath(env)}/config/${path}`, body, method)
type Workers = Record<string, Record<string, JsonValue>>
/** Whether the draft has them; null: it has nothing of its own there. */
const hasAll = (now: Config, workers: Workers): boolean =>
  fieldsOf(now).every((f) => {
    const to = workers[f.worker]?.[f.key]
    return to === undefined || (to === null ? f.source !== 'ui' : same(f.draft, to))
  })
/**
 * Changes the draft, which nothing reads until it is applied; null: back to where the value came from. What it gave is
 * read after it: to a key it knows iii cloud says what was so then. `typed`: the field it was typed in, where all that
 * comes of it is said; without it, it undoes what is there.
 */
export async function setDraft(env: Env, workers: Workers, typed?: string): Promise<Came<Config> | null> {
  const key = configKey(env)
  const tell = async (came: Came<Config> | null) => {
    if (came?.is !== 'done') {
      again((k) => k === key)
      return came
    }
    const gave = await configNow(env).catch(() => came.gave)
    told(key, gave)
    return { ...came, gave }
  }
  const came = await change<Config>({
    key,
    on: called(env),
    about: 'the draft',
    blind: true,
    not: typed ? unsavedText(typed) : 'Nothing was dropped',
    own: typed ? 'all' : 'done',
    send: async (write) => sure(readConfig, await configure(write, env, 'draft', { workers }, 'PATCH')),
    done: () => (typed ? 'It is in the draft' : 'The changes are dropped'),
    look: async () => {
      const now = await configNow(env)
      return hasAll(now, workers) && now
    },
  })
  return came?.is === 'not_known' ? { ...came, later: came.later.then(tell) } : tell(came)
}
export const unsavedText = (id: string): string => `What you typed in ${id} isn’t saved`
/** Applies the draft that was on the screen, or goes back to a version, when nobody changed anything meanwhile. */
export const applyConfig = (env: Env, seen: Config, back: number | null): Promise<boolean> => {
  const trace = traceOf(env, [back === null ? 'config.apply' : 'config.restore'])
  return configured<unknown>(env, {
    // It takes the draft as it is once it gets there: nothing goes into it until this one is known.
    alone: configKey(env),
    about: back === null ? 'applying the changes' : `going back to version ${back}`,
    not: 'Nothing changed',
    moved: async () => {
      const [now] = await Promise.all([configNow(env), trace.before()])
      const same = back === null ? draftMark(now) === draftMark(seen) : now.version === seen.version
      return !same && 'Somebody changed it meanwhile'
    },
    send: (write) =>
      configure(
        write,
        env,
        back === null ? 'apply' : `versions/${back}/restore`,
        { expected_version: seen.version },
        'POST',
      ),
    done: () => (back === null ? `${called(env)} takes the changes` : `${called(env)} goes back to version ${back}`),
    look: async () => {
      const { version } = await configNow(env)
      const theirs = `Somebody else changed what the workers of ${called(env)} are told meanwhile: it is at version ${version} now`
      return version !== seen.version && trace.did(theirs)
    },
    find: trace.find,
  })
}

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
export const changePassword = (env: Env, name: string, seen: Store, l: Login): Promise<boolean> => {
  const trace = traceOf(env, ['resource.rotate'])
  const now = async () => {
    const all = sure((raw) => readStores(raw, env.id), await cloud(`${envPath(env)}/resources`))
    return all.find((s) => s.id === seen.id)?.logins.find((x) => x.alias === l.alias)
  }
  return yes(
    changes<unknown>(env, {
      key: passwordKey(seen, l),
      about: `${name}’s new password`,
      not: `${name}’s password stays`,
      moved: async () => {
        const [x] = await Promise.all([now(), trace.before()])
        return (
          (!x || x.id !== l.id || x.changed !== l.changed || x.turn) && `Somebody changed ${name}’s password meanwhile`
        )
      },
      send: (write) =>
        write(
          `password ${env.id} ${seen.id} ${l.id} ${l.changed}`,
          `${storePath(env, seen)}/rotate-credentials`,
          l.id ? { credential_id: l.id } : undefined,
        ),
      done: () => `${name} gets a new password. The old one works until everybody has it.`,
      look: async () => {
        const x = await now()
        if (!x || (x.changed === l.changed && !x.turn)) return false
        return trace.did(`Somebody else gave ${name} on ${called(env)} a new password meanwhile`)
      },
      find: trace.find,
    }),
  )
}

/** One thing at a time about a store's file or copy. */
export const fileKey = (s: Store): string => `file ${s.id}`
const about = <T>(env: Env, s: Store, c: Omit<Change<T>, 'key' | 'read'>): Promise<boolean> =>
  yes(change<T>({ ...c, on: called(env), key: fileKey(s), read: () => againStore(s.id) }))
/** Its file, by a new reading; null: there is none. */
const fileOf = async (env: Env, s: Store) => {
  try {
    return readExport(await cloud(`${storePath(env, s)}/exports`), Date.now())
  } catch (e) {
    if (e instanceof Refusal && e.status === 404) return null
    throw e
  }
}
export const askExport = (env: Env, s: Store, name: string): Promise<boolean> =>
  about(env, s, {
    about: `the file of ${name}`,
    not: `${name} isn’t exported`,
    send: (write) => write(`export ${env.id} ${s.id}`, `${storePath(env, s)}/exports`),
    done: () => `${name} is being written to a file`,
    // The button is there only while there is none of these.
    look: async () => /queued|ready/.test((await fileOf(env, s))?.state ?? ''),
  })
export const dropExport = (env: Env, s: Store, id: string): Promise<boolean> =>
  about(env, s, {
    about: 'taking the file away',
    not: 'The file is still there',
    send: (write) => write(`drop ${id}`, `${storePath(env, s)}/exports/${id}`, undefined, 'DELETE'),
    done: () => 'The file is gone',
    look: async () => {
      const f = await fileOf(env, s)
      return f?.id !== id || !/queued|ready/.test(f.state)
    },
  })
/**
 * Opens the file. Its link opens everything the database has: only a person's own function is given one, and it goes
 * to the system and nowhere else.
 */
export const download = (env: Env, s: Store, id: string): Promise<boolean> =>
  about(env, s, {
    about: 'the file',
    not: 'The file can’t be opened',
    idle: true,
    own: 'done',
    send: async (write) => {
      const url = linkOf(await write(`open ${id}`, `${storePath(env, s)}/exports/${id}/download`, undefined, 'GET'))
      if (!url) throw new Refusal('UNREADABLE', 'iii cloud gave no link to it')
      openUrl(url)
    },
    done: () => 'It opens',
  })
export const copyNow = (env: Env, s: Store, name: string): Promise<boolean> => {
  const newest = async () => (await readNow(readCopies, `${storePath(env, s)}/backups`)).all[0]?.id ?? null
  let before: string | null | undefined
  return about(env, s, {
    about: `a copy of ${name}`,
    not: `${name} isn’t copied`,
    moved: async () => {
      before = await newest().catch(() => undefined)
      return null
    },
    send: async (write) => {
      const made = obj(await write(`copy ${env.id} ${s.id}`, `${storePath(env, s)}/backup`))
      if (made?.state === 'failed') throw new Refusal('NOT_COPIED', 'the copy failed')
      return true
    },
    done: () => `${name} is being copied`,
    // A copy is in the list once it is whole, which takes as long as it takes: without it nobody can say no.
    sure: 5 * MINUTE,
    look: async () => (before !== undefined && (await newest()) !== before ? true : null),
  })
}

// ── How it is set ───────────────────────────────────────────────────────────

/** Its settings change one at a time, and it is stopped or sent again while none does. */
export const settingsKey = (env: Pick<Env, 'id'>): string => `settings ${env.id}`
/** The last thing changed from this screen, and all of it before: iii cloud doesn't keep what it was. */
const [last, setLast] = createSignal<{ id: string; word: Word; before: Settings } | null>(null)
export const lastChange = (env: Pick<Env, 'id'>) => (last()?.id === env.id ? last() : null)
const settingsNow = async (env: Env) => sure(readSettings, await cloud(envPath(env)))
/** `as`: with what goes with the word as it was then, when it is put back. */
export const saveSetting = async (
  env: Env,
  seen: Settings,
  word: Word,
  to: string | null,
  workers: readonly string[],
  as = seen,
): Promise<boolean> => {
  const body = bodyOf(as, word, to, workers)
  const like = (s: Settings) => JSON.stringify([worthOf(s, word), bodyOf(s, word, to, workers)])
  const trace = traceOf(env, ['environment.update'])
  const came = await changes<unknown>(env, {
    key: settingsKey(env),
    blind: true,
    about: 'the change',
    not: 'It stays as it was',
    moved: async () => {
      const [now] = await Promise.all([settingsNow(env), trace.before()])
      return like(now) !== like(seen) && 'Somebody changed it meanwhile'
    },
    send: (write) =>
      write(`setting ${env.id} ${JSON.stringify([worthOf(seen, word), body])}`, envPath(env), body, 'PATCH'),
    done: () => (word === 'name' ? 'It has another name now' : 'Saved. It counts from the next deploy on.'),
    look: async () => {
      const now = await settingsNow(env)
      const is = worthOf(now, word)
      if (is === worthOf(seen, word)) return false
      const theirs = `Somebody changed it meanwhile: ${isText(now, word)}`
      return isSameWorth(word, is, to) ? trace.did(theirs) : new Meanwhile(theirs)
    },
  })
  const keep = () => setLast(as === seen ? { id: env.id, word, before: seen } : null)
  if (isDone(came)) keep()
  if (came?.is === 'not_known') void came.later.then((x) => isDone(x) && keep())
  return isDone(came)
}
/** The code that serves once more, with what was set since: the version it makes, as `sendAgain` says it. */
export const deployAgain = async (env: Env, serves: Deployment): Promise<{ id: string | null } | null> => {
  const newest = () => readNow(readDeployments, `${envPath(env)}/deployments`)
  const came = await changes(env, {
    key: settingsKey(env),
    alone: versionKey(env),
    about: `sending #${serves.number}’s commit again`,
    not: `Couldn’t deploy to ${called(env)}`,
    moved: async () => {
      const [now] = await newest()
      return now?.id !== serves.id && `#${now?.number ?? 0} is newer than #${serves.number}`
    },
    send: async (write) =>
      readDeployment(
        await write(`deploy ${env.id} ${serves.id}`, `${envPath(env)}/deployments`, { commit: serves.sha }),
      ),
    done: (made) =>
      `${called(env)} gets #${serves.number}’s commit again, with what was changed. It goes up as ${made ? `#${made.number}` : 'a new version'}`,
    ...comes(env, serves.number, serves.sha),
  })
  return came?.is === 'done' ? { id: came.gave?.id ?? null } : null
}
export const stop = (env: Env): Promise<boolean> => {
  const trace = traceOf(env, ['environment.stop'])
  return yes(
    changes(env, {
      key: settingsKey(env),
      about: `stopping ${called(env)}`,
      not: `${called(env)} goes on running`,
      moved: async () => {
        if ((await settingsNow(env)).status !== 'active') return 'It doesn’t run any more'
        return void (await trace.before())
      },
      send: (write) => write(`stop ${env.id} ${env.current?.id}`, `${envPath(env)}/machines/stop`),
      done: () => `${called(env)} is stopping`,
      look: () => trace.left(`Somebody else stopped ${called(env)} meanwhile`),
      find: trace.find,
    }),
  )
}

export const domainKey = (env: Pick<Env, 'id'>, host: string): string => `domain ${env.id} ${host}`
export const addDomain = (env: Env, host: string): Promise<boolean> => {
  const trace = traceOf(env, ['domain.add'], host)
  return yes(
    changes<unknown>(env, {
      key: domainKey(env, ''),
      about: host,
      not: `${host} wasn’t added`,
      moved: () => trace.before().then(() => null),
      send: (write) => write(`domain ${env.id} ${host}`, `${envPath(env)}/domains`, { hostname: host }),
      done: () => `${host} waits for its records`,
      look: async () =>
        (await domainsNow(env)).some((d) => d.host === host) &&
        trace.did(`Somebody else added ${host} to ${called(env)} meanwhile`),
      find: trace.find,
    }),
  )
}
/** Looks at its records once more: nothing of it changes by that. */
export const checkDomain = async (env: Env, d: Domain): Promise<boolean> => {
  const came = await changes(env, {
    key: domainKey(env, d.host),
    about: d.host,
    not: `${d.host} couldn’t be checked`,
    idle: true,
    own: 'done',
    send: async (write) =>
      readDomain(await write(`check ${d.id} ${Date.now()}`, `${envPath(env)}/domains/${d.id}/check`)),
    done: (now) => (now ? `${d.host}: ${DOMAIN[now.status][0].toLowerCase()}` : ''),
  })
  if (came?.is === 'done' && came.gave) toast(came.says, came.gave.status === 'failed' ? 'error' : 'info')
  return isDone(came)
}
