import { useEffect, useState } from 'react'
import { type SavedSecret, savedSecrets } from '@/lib/saved-secrets'

const NONE: readonly SavedSecret[] = []

/** The saved secrets by name, asked for when `open` and forgotten when not. */
export function useSavedSecrets(open: boolean): readonly SavedSecret[] {
  const [saved, setSaved] = useState(NONE)
  useEffect(() => {
    if (!open) return
    let live = true
    void savedSecrets().then((found) => {
      if (live) setSaved(found)
    })
    return () => {
      live = false
      setSaved(NONE)
    }
  }, [open])
  return saved
}
