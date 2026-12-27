import { Button } from '@/components/shadcn/button'
import { clearSaveNotices, useSaveNotices } from '@/lib/save-notices'

/** What went wrong with saves, until the person says they have read it. */
export function SaveNotices() {
  const notices = useSaveNotices()
  if (notices.length === 0) return null
  return (
    <div className="flex items-start justify-between gap-3">
      <div
        role="alert"
        // biome-ignore lint/a11y/noNoninteractiveTabindex: many notices scroll and must be reachable by keyboard
        tabIndex={0}
        className="flex max-h-40 min-w-0 flex-col gap-1 overflow-y-auto text-pretty text-sm leading-5 text-destructive [overflow-wrap:anywhere] focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:ring-inset focus-visible:outline-none"
      >
        {notices.map((notice) => (
          <p key={notice}>{notice}</p>
        ))}
      </div>
      <Button
        type="button"
        variant="outline"
        size="sm"
        onClick={clearSaveNotices}
      >
        Got it
      </Button>
    </div>
  )
}
