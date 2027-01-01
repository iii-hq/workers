import { ChevronRight } from '@iii-workers/icons'
import { Pressable } from '@/components/ui/Pressable'
import './fold-line.css'

/** Stands for what a fold hides, and opens it (`turn-folds.ts`). */
export function FoldLine({
  label,
  open,
  onToggle,
}: {
  label: string
  open: boolean
  onToggle: () => void
}) {
  return (
    <div className="chat-fold-line" data-fold-line="">
      <Pressable
        className="chat-fold-line__button"
        data-message-action="toggle"
        aria-expanded={open}
        onClick={onToggle}
      >
        {label}
        <ChevronRight aria-hidden="true" className="size-4 shrink-0" />
      </Pressable>
    </div>
  )
}
