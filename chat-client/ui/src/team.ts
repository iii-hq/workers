/** The team as `identity` tells it. */

export interface OpenInvite {
  id: string
  name: string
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
  members: Member[]
  invites: OpenInvite[]
}

/** What `identity` is asked about: the team of another engine, or the one of this engine. */
export const at = (server: string | null) => (server ? { server } : {})

/**
 * The address somebody's other machines join at, when an account is all that brought them here. `identity` makes them
 * no invite: it would outlast the account. Null for everybody else.
 */
export function addressForAccount(team: TeamList, name: string | undefined): string | null {
  const me = team.members.find((m) => m.active && m.name === name)
  if (!me || me.provider === 'invite') return null
  return me.machines.every((m) => m.expires_at) ? team.url : null
}
