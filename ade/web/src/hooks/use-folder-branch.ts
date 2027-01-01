import { useEffect, useState } from 'react'
import { getIiiClient } from '@/lib/iii-client'

/**
 * The branch checked out in a folder, for a line that names where a chat
 * runs. `null` while it is read, outside a repository, on a detached HEAD and
 * on a stack without the shell worker: the line then names the folder alone.
 * Read again when `refresh` changes (a turn ended: the agent may have
 * switched branches).
 */
export function useFolderBranch(
  folder: string | null,
  enabled: boolean,
  refresh: unknown,
): string | null {
  const [found, setFound] = useState<{
    folder: string
    branch: string | null
  } | null>(null)

  // biome-ignore lint/correctness/useExhaustiveDependencies: `refresh` is a re-run token, not read by the effect body
  useEffect(() => {
    if (!enabled || !folder) return
    let cancelled = false
    void (async () => {
      let branch: string | null = null
      try {
        const client = await getIiiClient()
        const result = await client.call<{
          exit_code: number | null
          stdout: string
        }>('shell::exec', {
          command: 'git',
          // fsmonitor off: a repository's own config must not run a hook here.
          args: [
            '--no-optional-locks',
            '-c',
            'core.fsmonitor=false',
            'branch',
            '--show-current',
          ],
          cwd: folder,
          timeout_ms: 5_000,
        })
        if (result.exit_code === 0) branch = result.stdout.trim() || null
      } catch {
        // No shell worker, or the folder is out of its reach: no branch.
      }
      if (!cancelled) setFound({ folder, branch })
    })()
    return () => {
      cancelled = true
    }
  }, [folder, enabled, refresh])

  return enabled && found?.folder === folder ? found.branch : null
}
