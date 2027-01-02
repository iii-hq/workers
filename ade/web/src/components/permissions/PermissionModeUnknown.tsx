import { useEffect, useState } from 'react'
import { StatusPanel } from '@/components/ui/StatusPanel'

/** Until then "Checking…" in the message box says enough. */
const SAY_SO_AFTER_MS = 30_000

/** Mounted while nobody knows whether there is an approval gate, which is
    asked again and again: says so once that lasts. */
export function PermissionModeUnknown() {
  const [lasts, setLasts] = useState(false)
  useEffect(() => {
    const timer = setTimeout(() => setLasts(true), SAY_SO_AFTER_MS)
    return () => clearTimeout(timer)
  }, [])
  return lasts ? (
    <StatusPanel
      role="status"
      className="mb-2"
      headline="iii can’t tell right now whether it asks you first"
      detail="This page has been asking for a while and got no answer. It keeps asking, and shows the permission mode as soon as it knows."
    />
  ) : null
}
