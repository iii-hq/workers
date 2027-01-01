import type { PersonRef } from './api'
import { Avatar, type FaceSize } from './bits'
import { presence } from './people'
import { useScreen } from './screen'

/** Somebody's face, with a dot while they are there. */
export function PresentFace({ person, size }: { person: PersonRef; size?: FaceSize }) {
  const { people, status } = useScreen()
  const is = presence(
    people.find((p) => p.name === person.name),
    status.can.people,
  )
  return (
    <span className="tc-face">
      <Avatar person={person} size={size} />
      {is === 'active' ? <span aria-hidden className="tc-presence" title="Active" /> : null}
    </span>
  )
}
