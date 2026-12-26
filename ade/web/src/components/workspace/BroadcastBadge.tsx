import { EyeOff } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import { setBroadcasting, useBroadcasting } from '@/lib/broadcast/store'

/**
 * Broadcast mode is on: always in view, since a page with nothing to hide
 * looks the same without it. A click turns it off.
 */
export function BroadcastBadge({
  touch = false,
  floating = false,
}: {
  touch?: boolean
  /** Over a page without the console's header: a page opened on its own,
   *  the settings. */
  floating?: boolean
}) {
  if (!useBroadcasting()) return null
  const badge = (
    <Button
      variant="default"
      size={touch ? 'icon-touch' : 'sm'}
      aria-label="Broadcast mode is on. Turn it off"
      title="Personal details are hidden. Click to show them again."
      onClick={() => setBroadcasting(false)}
    >
      <EyeOff className={touch ? 'size-5' : 'size-4'} aria-hidden />
      {touch ? null : 'Broadcast mode'}
    </Button>
  )
  return floating ? (
    // Above the bar that saves, whose buttons reach the middle on a phone.
    <div className="fixed bottom-20 left-1/2 z-60 -translate-x-1/2">
      {badge}
    </div>
  ) : (
    badge
  )
}
