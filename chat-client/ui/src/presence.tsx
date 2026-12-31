import type { PersonRef } from './api'
import { Avatar } from './bits'
import { presence } from './people'
import { useScreen } from './screen'

/** Somebody's face, with a dot that says whether they are there. A server that does not know leaves it out. */
export function PresentFace({ person, size }: { person: PersonRef; size?: 'sm' | 'lg' }) {
  const { people, status } = useScreen()
  const is = presence(
    people.find((p) => p.name === person.name),
    status.can.people,
  )
  return (
    <span className="tc-face" data-size={size}>
      <Avatar person={person} size={size} />
      {is ? (
        <span aria-hidden className="tc-presence" data-is={is} title={is === 'active' ? 'Active' : 'Away'} />
      ) : null}
    </span>
  )
}
