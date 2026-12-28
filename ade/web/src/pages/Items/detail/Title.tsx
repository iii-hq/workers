// From T3 Code (MIT), see ade/NOTICE.
import { useItemActions } from './item-actions'

export function Title() {
  const { answer } = useItemActions()
  return (
    <h2
      dir="auto"
      className="min-h-6 min-w-0 text-base leading-snug font-semibold wrap-anywhere"
    >
      {answer.item.title}
    </h2>
  )
}
