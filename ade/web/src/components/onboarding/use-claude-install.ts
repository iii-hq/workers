import { useCallback, useEffect, useRef, useState } from 'react'
import {
  type ClaudeInstallOutcome,
  type ClaudeInstallProgress,
  installClaude,
} from '@/lib/onboarding/claude-install'

/**
 * Installs Claude Code while `wanted`, once: it follows the install until it
 * ends or `wanted` turns false (the worker carries on by itself), and starts
 * again only from `retry`.
 */
export function useClaudeInstall(wanted: boolean, onInstalled: () => void) {
  const [progress, setProgress] = useState<ClaudeInstallProgress | null>(null)
  const [outcome, setOutcome] = useState<ClaudeInstallOutcome | null>(null)
  const following = useRef<AbortController | null>(null)
  const onInstalledRef = useRef(onInstalled)
  onInstalledRef.current = onInstalled

  const start = useCallback(() => {
    const abort = new AbortController()
    following.current = abort
    setProgress(null)
    setOutcome(null)
    void installClaude({ onProgress: setProgress, signal: abort.signal }).then(
      (ended) => {
        if (!ended) return
        setOutcome(ended)
        if (ended.kind === 'succeeded') onInstalledRef.current()
      },
    )
  }, [])

  useEffect(() => {
    if (!wanted) return
    start()
    return () => following.current?.abort()
  }, [wanted, start])

  return { progress, outcome, retry: start }
}
