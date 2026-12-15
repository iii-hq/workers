import { useEffect, useState } from 'react'
import { fetchDefaultWorkingDir } from '@/lib/working-dir'

/**
 * The stack's default working folder (the harness's launch folder), once
 * `enabled`; null until it resolves, or when there is none. A chat started
 * without a folder runs there, so lists treat it as "no folder".
 */
export function useDefaultWorkingDir(enabled: boolean): string | null {
  const [dir, setDir] = useState<string | null>(null)
  useEffect(() => {
    if (!enabled) return
    let cancelled = false
    void fetchDefaultWorkingDir().then((resolved) => {
      if (!cancelled) setDir(resolved)
    })
    return () => {
      cancelled = true
    }
  }, [enabled])
  return dir
}
