import { Badge, ListItem } from '@iii-dev/console-ui'
import { BadgeCheck, ShieldAlert } from '@iii-workers/icons'
import type { Person } from '../api'
import { Avatar } from '../bits'

/** Somebody the team's list does not name any more. */
export const GONE: Person = {
  name: '',
  display_name: '',
  avatar_url: null,
  me: false,
  admin: false,
  joined_at: null,
  active: false,
  in_chat: false,
  key_changed: false,
  verified: false,
  active_now: false,
  status: null,
  title: null,
  zone: null,
  paused: false,
  paused_until: null,
}

export function PersonRow({ person: p, onOpen }: { person: Person; onOpen: () => void }) {
  return (
    <ListItem
      className="tc-person"
      description={!p.active ? 'Left the team' : !p.in_chat ? 'Not here yet' : `@${p.name}`}
      label={
        <>
          {p.display_name}
          {p.me ? ' (you)' : ''}
        </>
      }
      leading={<Avatar person={p} />}
      onClick={onOpen}
      trailing={
        <>
          {p.key_changed ? (
            <Badge variant="warn">
              <ShieldAlert size={16} /> Key changed
            </Badge>
          ) : p.verified ? (
            <BadgeCheck aria-label="Verified" size={16} />
          ) : null}
          {p.admin ? <Badge>Admin</Badge> : null}
        </>
      }
    />
  )
}
