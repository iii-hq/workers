import { useCallback } from 'react'
import { folderGh, type GhRunner, githubWorkerGh } from '@/lib/chat-aside'
import { getIiiClient } from '@/lib/iii-client'

/**
 * `gh` for a chat's pull requests: through the github worker when it is there,
 * otherwise in the chat's folder. Null while neither is.
 */
export function useGhRunner({
  githubAvailable,
  shellAvailable,
  workingDir,
}: {
  githubAvailable: boolean
  shellAvailable: boolean
  workingDir: string | null
}): (() => Promise<GhRunner>) | null {
  const folder = githubAvailable ? null : workingDir
  const read = useCallback(async () => {
    const client = await getIiiClient()
    const call = client.call.bind(client)
    return folder ? folderGh(call, folder) : githubWorkerGh(call)
  }, [folder])
  return githubAvailable || (shellAvailable && workingDir) ? read : null
}
