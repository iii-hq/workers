/** What a person does to the team's computers: on, off, and a new one. */

import { isLost, once, write } from './actions'
import type { Team } from './model/api'
import { type Computer, isSame, readComputers } from './model/computers'
import { why } from './model/words'
import { again, cloud, toast } from './store'

export const computersPath = (team: Pick<Team, 'id'>): string => `/teams/${team.id}/computers`
const read = (team: Team): void => again((k) => k === `computers ${team.id}` || k === `sizes ${team.id}`)
export const turnKey = (c: Pick<Computer, 'id'>): string => `computer ${c.id}`

export const turnOn = (team: Team, c: Computer): Promise<boolean | null> =>
  once(turnKey(c), async () => {
    try {
      await write(`on ${c.id}`, `${computersPath(team)}/${c.id}/start`)
      return true
    } catch (e) {
      toast(
        isLost(e)
          ? `No answer. Look at whether ${c.name} starts before you try again.`
          : `${c.name} stays off: ${why(e)}`,
        'error',
      )
      return false
    } finally {
      read(team)
    }
  })

/** What runs on it ends: only the one that was on the screen, on since then. */
export const turnOff = (team: Team, seen: Computer): Promise<boolean | null> =>
  once(turnKey(seen), async () => {
    let sent = false
    try {
      const now = readComputers(await cloud(computersPath(team)))?.all.find((c) => c.id === seen.id)
      if (!isSame(seen, now)) {
        const how = !now
          ? 'isn’t there any more'
          : now.power === 'on'
            ? 'was turned on again meanwhile'
            : 'isn’t on any more'
        toast(`${seen.name} ${how}. Nothing was sent.`, 'error')
        return false
      }
      sent = true
      await write(`off ${seen.id} ${seen.since}`, `${computersPath(team)}/${seen.id}/stop`)
      return true
    } catch (e) {
      toast(
        sent && isLost(e)
          ? `No answer. Look at whether ${seen.name} is on before you try again.`
          : `${seen.name} stays on: ${why(e)}`,
        'error',
      )
      return false
    } finally {
      read(team)
    }
  })

export interface NewOne {
  name: string
  size: string
  disk: number
  shared: boolean
}
export const createKey = (team: Pick<Team, 'id'>): string => `create ${team.id}`
/** null: it is being made; else why it isn't. Asked again after a lost answer it is the same one, never two. */
export const create = (team: Team, one: NewOne): Promise<{ failed: string | null } | null> =>
  once(createKey(team), async () => {
    try {
      await write(`create ${team.id} ${one.name} ${one.size} ${one.disk} ${one.shared}`, computersPath(team), {
        name: one.name,
        size: one.size,
        disk_gib: one.disk,
        access: one.shared ? 'team' : 'owner',
      })
      return { failed: null }
    } catch (e) {
      return { failed: isLost(e) ? 'No answer. It may be on its way: trying again never makes two.' : `${why(e)}.` }
    } finally {
      read(team)
    }
  })
