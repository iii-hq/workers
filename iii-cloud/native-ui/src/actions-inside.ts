/**
 * What a person changes inside an environment: its values, and a restart so
 * that they are read. A value is given to the call and to nothing else: not
 * to a message, a key or a log, whatever comes of it.
 */

import { iii, type JsonObject } from '@iii-dev/native-ui'
import { isLost, once, write } from './actions'
import { type Env, list, obj, str, time } from './model/api'
import { and, called, Refusal, why } from './model/words'
import { again, againEnv, cloud, envPath, toast } from './store'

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
/** Starts these groups again, when the version that was on the screen still serves. */
export const restart = (env: Env, groups: readonly string[]): Promise<boolean | null> =>
  once(restartKey(env, groups), async () => {
    let sent = false
    try {
      const serves = str(obj(await cloud(`${envPath(env)}/machines`))?.current_deployment_id)
      if (serves && serves !== env.current?.id) {
        toast('Another version went live meanwhile. Nothing was sent.', 'error')
        return false
      }
      sent = true
      for (const g of groups)
        await write(`restart ${env.id} ${g}`, `${envPath(env)}/machines/groups/${encodeURIComponent(g)}/restart`)
      toast(`${and(groups)} ${groups.length > 1 ? 'restart' : 'restarts'} on ${called(env)}`, 'success')
      return true
    } catch (e) {
      toast(
        sent && isLost(e)
          ? `No answer about ${and(groups)}. Look at its machines before you try again.`
          : `Couldn’t restart ${and(groups)}: ${why(e)}`,
        'error',
      )
      return false
    } finally {
      again((k) => k.startsWith('setters'))
      againEnv(env.id)
    }
  })
