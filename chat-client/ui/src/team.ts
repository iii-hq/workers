/** The team as `identity` tells it. */

export interface OpenInvite {
  id: string
  /** Empty for a link that lets in anybody who has it; Kanban makes those. */
  name: string
  anyone?: boolean
  /** How many machines came in with such a link. */
  used?: number
  admin: boolean
  expires_at: string
}

export interface Member {
  name: string
  display_name: string
  admin: boolean
  /** False for somebody who was removed: their name is still theirs. */
  active: boolean
  /** `invite`, or who vouches for their account. */
  provider: string
  /** One that came with an invite stays until it is removed; an account's has an end, and is asked for again. */
  machines: { expires_at: string | null }[]
}

export interface TeamList {
  host: string | null
  /** Where the others reach this computer. */
  url: string | null
  /** Whose accounts come in without an invite; an `identity` older than this says nothing. */
  accounts?: string | null
  members: Member[]
  invites: OpenInvite[]
}

/** What `identity` is asked about: the team of another engine, or the one of this engine. */
export const at = (server: string | null) => (server ? { server } : {})

/** An invite that lets in whoever has it: they say their name. */
export const forAnybody = (invite: string) => /(#|%23)idl_/.test(invite)

export const isAddress = (url: string) => /^wss?:\/\/[^\s/]+\S*$/.test(url.trim())

/** What a server is known by: the `host[:port]` of its address. */
export const hostOf = (address: string) => new URL(address).host

/** The ADE of everybody's own machine, where its own settings leave it. */
const ADE = 'http://localhost:3113'

/** Opens Team chat on the machine it is clicked on, which asks whether to join this team. */
export const linkTo = (address: string) =>
  `${ADE}/#/worker/chat-client/chat-client?context=${encodeURIComponent(JSON.stringify({ join: address }))}`

/** The one link for everybody, on a team people come to with an account. It says no secret: the account does. */
export function teamLink(team: TeamList | null): string | null {
  if (!team?.url) return null
  const accounts = team.accounts || team.members.some((m) => m.active && m.provider !== 'invite')
  return accounts ? linkTo(team.url) : null
}

/** The address a link asks to join. An invite is not taken from one: whoever has it pastes it. */
export function askedToJoin(context: unknown): string | null {
  const join = (context as { join?: unknown } | null)?.join
  if (typeof join !== 'string' || !isAddress(join) || join.includes('#')) return null
  return URL.canParse(join) ? join.trim() : null
}

/**
 * The address somebody's other machines join at, when an account is all that brought them here. `identity` makes them
 * no invite: it would outlast the account. Null for everybody else.
 */
export function addressForAccount(team: TeamList, name: string | undefined): string | null {
  const me = team.members.find((m) => m.active && m.name === name)
  if (!me || me.provider === 'invite') return null
  return me.machines.every((m) => m.expires_at) ? team.url : null
}
