/** What a person does to the team's computers: on, off, and a new one. */

import { type Came, change, isDone } from './change'
import type { Team } from './model/api'
import { Meanwhile } from './model/became'
import { type Computer, isSame, readComputers } from './model/computers'
import { again, cloud, isMine, sure } from './store'

export const computersPath = (team: Pick<Team, 'id'>): string => `/teams/${team.id}/computers`
const read = (team: Team) => () => again((k) => k === `computers ${team.id}` || k === `sizes ${team.id}`)
const allNow = async (team: Team) => sure(readComputers, await cloud(computersPath(team))).all
export const turnKey = (c: Pick<Computer, 'id'>): string => `computer ${c.id}`

export const turnOn = async (team: Team, c: Computer): Promise<boolean> =>
  isDone(
    await change({
      key: turnKey(c),
      about: `turning ${c.name} on`,
      not: `${c.name} stays off`,
      own: 'done',
      send: (write) => write(`on ${c.id}`, `${computersPath(team)}/${c.id}/start`),
      done: () => `${c.name} is starting`,
      look: async () => (await allNow(team)).some((x) => x.id === c.id && (x.power === 'on' || x.power === 'coming')),
      read: read(team),
    }),
  )

/** What runs on it ends: only the one that was on the screen, on since then. */
export const turnOff = async (team: Team, seen: Computer): Promise<boolean> => {
  const now = async () => (await allNow(team)).find((c) => c.id === seen.id)
  return isDone(
    await change<unknown>({
      key: turnKey(seen),
      about: `turning ${seen.name} off`,
      not: `${seen.name} stays on`,
      own: 'done',
      moved: async () => {
        const c = await now()
        if (isSame(seen, c)) return null
        const how = !c
          ? 'isn’t there any more'
          : c.power === 'on'
            ? 'was turned on again meanwhile'
            : 'isn’t on any more'
        return `${seen.name} ${how}`
      },
      send: (write) => write(`off ${seen.id} ${seen.since}`, `${computersPath(team)}/${seen.id}/stop`),
      done: () => `${seen.name} is turning off`,
      look: async () => {
        const c = await now()
        if (isSame(seen, c)) return false
        return c?.power === 'on' ? new Meanwhile(`${seen.name} was turned on again meanwhile`) : true
      },
      read: read(team),
    }),
  )
}

export interface NewOne {
  name: string
  size: string
  disk: number
  shared: boolean
}
export const createKey = (team: Pick<Team, 'id'>): string => `create ${team.id}`
/** Another name is another computer. */
export const madeKey = (team: Pick<Team, 'id'>, name: string): string => `${createKey(team)} ${name}`
/** Asked again while nobody knows what became of it, it is the same one, never two. */
export const create = (team: Team, one: NewOne): Promise<Came<unknown> | null> =>
  change<unknown>({
    key: createKey(team),
    alone: madeKey(team, one.name),
    about: one.name,
    not: `${one.name} isn’t made`,
    own: 'all',
    send: (write) =>
      write(`create ${team.id} ${one.name} ${one.size} ${one.disk} ${one.shared}`, computersPath(team), {
        name: one.name,
        size: one.size,
        disk_gib: one.disk,
        access: one.shared ? 'team' : 'owner',
      }),
    done: () => `${one.name} is being made`,
    look: async () => {
      const made = (await allNow(team)).find((c) => c.name === one.name)
      const theirs = !!made?.person && !isMine(made.person, false)
      return theirs ? new Meanwhile(`Somebody else made ${one.name} meanwhile`) : !!made
    },
    read: read(team),
  })
