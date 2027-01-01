/* Generate: the worker writes a commit message for the ticked changes.
   The page describes them (a stat and a unified diff, via git.ts plumbing)
   and hands the text to `shell::scm::commit-message`, which picks who writes:
   the model set in the worker's `commit_messages` settings, else the router's
   small model. With a router too old for that it asks the model the chat
   composer has picked, which only the console knows, so it rides along as
   `fallback_model`. */

import type { Host } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useRef, useState } from 'react'
import { describeChanges } from './describe-changes'
import type { GitComparisonEntry } from './git'
import { gitRecentSubjects } from './git-log'
import { writingScope } from './writing-scope'

export interface CommitMessageConfig {
  model: string | null
  thinking: string
  instructions: string
}

export type GenerateState =
  | { phase: 'idle' }
  | { phase: 'writing'; files: number }
  | { phase: 'error'; message: string; noModel: boolean }

/** What to do with a message that was written before. */
export type MessageChange = 'shorter' | 'again'

export interface GeneratedMessage {
  message: string
  model: string
}

/** A router model id reads better without its provider prefix. */
export function modelLabel(model: string): string {
  const separator = model.indexOf('::')
  return separator === -1 ? model : model.slice(separator + 2)
}

export function isNoModelError(code: string | undefined, message: string): boolean {
  return code === 'NO_MODEL' || /no model/i.test(message)
}

export function useCommitMessage(host: Host, root: string | null, conversationId: string | null | undefined) {
  const [state, setState] = useState<GenerateState>({ phase: 'idle' })
  const [config, setConfig] = useState<CommitMessageConfig | null>(null)
  const seqRef = useRef(0)

  const fallbackModel = useCallback(
    () => host.chat?.composerModel?.(conversationId ?? null) ?? null,
    [host, conversationId],
  )

  const loadConfig = useCallback(() => {
    host.iii
      .call<CommitMessageConfig>('shell::scm::commit-message-config', {})
      .then(setConfig)
      // An older worker without the function: Generate still works on the fallback.
      .catch(() => setConfig(null))
  }, [host])

  useEffect(() => loadConfig(), [loadConfig])

  const generate = useCallback(
    async (
      entries: readonly GitComparisonEntry[],
      revision?: { previous: string; change: MessageChange },
    ): Promise<GeneratedMessage | null> => {
      if (root === null || entries.length === 0) return null
      const seq = ++seqRef.current
      setState({ phase: 'writing', files: entries.length })
      try {
        const [changes, subjects, scope] = await Promise.all([
          describeChanges(host, root, entries),
          gitRecentSubjects(host, root),
          writingScope(host, root).catch(async (error: unknown) => {
            // A model set for commit messages writes alone, without these
            // settings. Asked now: it may have been taken back since.
            const now = await host.iii
              .call<CommitMessageConfig>('shell::scm::commit-message-config', {})
              .catch(() => null)
            if (now?.model) return undefined
            // Without drafts the chat's model writes, and no such setting exists.
            const old = await host.iii.call('router::kinds', {}, { timeoutMs: 5_000 }).then(
              () => false,
              (failed: unknown) => errorCode(failed) === 'function_not_found',
            )
            if (old) return undefined
            throw error
          }),
        ])
        const out = await host.iii.call<GeneratedMessage>(
          'shell::scm::commit-message',
          { changes, recent_subjects: subjects, scope, fallback_model: fallbackModel(), ...revision },
          // A model may take a while on a large diff; the worker caps it at 120 s.
          { timeoutMs: 150_000 },
        )
        if (seqRef.current !== seq) return null
        setState({ phase: 'idle' })
        return out
      } catch (err: unknown) {
        if (seqRef.current !== seq) return null
        const message = errorMessage(err)
        setState({ phase: 'error', message, noModel: isNoModelError(errorCode(err), message) })
        return null
      }
    },
    [host, root, fallbackModel],
  )

  /** Stop waiting: a late answer is dropped. */
  const stop = useCallback(() => {
    seqRef.current++
    setState({ phase: 'idle' })
  }, [])

  return {
    state,
    config,
    loadConfig,
    generate,
    stop,
    /** The model set for commit messages; null when the default writes. */
    model: config?.model ?? null,
  }
}
