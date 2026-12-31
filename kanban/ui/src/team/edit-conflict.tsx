import { ShadcnButton } from '@iii-dev/console-ui'
import { TriangleAlert } from '@iii-workers/icons'

/** Over an editor whose text somebody else changed meanwhile: what they wrote, and the way to take it. */
export function EditConflict({
  field,
  who,
  theirs,
  onTheirs,
}: {
  field: 'title' | 'description'
  who: string
  theirs: string
  onTheirs: () => void
}) {
  return (
    <div className="kb-banner kb-conflict" role="alert">
      <TriangleAlert size={16} />
      <div className="kb-banner__text">
        <p className="kb-banner__title">
          {who} changed the {field} while you were writing
        </p>
        <p className="kb-banner__detail">Copy what you need from theirs into yours, then save, or keep theirs.</p>
        <pre className="kb-conflict__theirs">{theirs || '(empty)'}</pre>
        <div className="kb-banner__actions">
          <ShadcnButton onClick={onTheirs} size="sm" type="button" variant="outline">
            Drop mine, keep theirs
          </ShadcnButton>
        </div>
      </div>
    </div>
  )
}
