import { ChevronRight } from 'lucide-react'
import { BackgroundStatusDot } from './BackgroundStatusDot'
import { type BackgroundItem, chipLabel, itemTone } from './background-items'
import './background.css'

/**
 * The chip on the call that started a background shell (§3.4): "Running in
 * background · shell 2" while it runs, then how it ended ("Exited 0 · 4
 * min"). It opens the same live output as the tray's row.
 */
export function BackgroundCallChip({
  item,
  onOpen,
}: {
  item: BackgroundItem
  onOpen: (id: string) => void
}) {
  const label = chipLabel(item)
  return (
    <button
      type="button"
      className="background-chip inline-flex h-7 max-w-full min-w-0 items-center gap-1.5 rounded-md px-2 font-sans text-xs font-medium transition-colors duration-(--motion-duration-control) focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none"
      data-background-chip={item.id}
      data-tone={itemTone(item)}
      aria-label={`${label}: show its output`}
      onClick={() => onOpen(item.id)}
    >
      <BackgroundStatusDot item={item} />
      <span className="min-w-0 truncate tabular-nums">{label}</span>
      <ChevronRight aria-hidden="true" className="size-4 shrink-0" />
    </button>
  )
}
