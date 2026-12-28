// From T3 Code (MIT), see ade/NOTICE.
import { useItemActions } from './item-actions'
import { SaidText } from './SaidText'
import { Section } from './Section'

export function Description() {
  const { body } = useItemActions().answer
  return (
    <Section title="Description">
      {body.value.trim() ? (
        <SaidText text={body} />
      ) : (
        <p className="text-xs text-ink-faint">There is no description.</p>
      )}
    </Section>
  )
}
