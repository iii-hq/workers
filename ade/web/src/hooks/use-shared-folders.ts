import { useEffect, useState } from 'react'
import { fetchSharedFolders } from '@/lib/working-dir'

const AGAIN_MS = 5_000

/**
 * The folder that chats without one share (`fetchSharedFolders`), once
 * `enabled`; null until the harness has said. A stack that is still starting
 * is asked again.
 */
export function useSharedFolders(enabled: boolean): readonly string[] | null {
  const [folders, setFolders] = useState<readonly string[] | null>(null)
  useEffect(() => {
    if (!enabled) return
    let timer: ReturnType<typeof setTimeout> | undefined
    let stopped = false
    const ask = () => {
      fetchSharedFolders().then(
        (found) => {
          if (!stopped) setFolders(found)
        },
        () => {
          if (!stopped) timer = setTimeout(ask, AGAIN_MS)
        },
      )
    }
    ask()
    return () => {
      stopped = true
      clearTimeout(timer)
    }
  }, [enabled])
  return folders
}
