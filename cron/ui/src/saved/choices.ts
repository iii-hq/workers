/** What the editor offers to choose from: models and profiles, and chats by their titles. */

import type { Host, SelectorGroup } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useState } from 'react'

type Json = Record<string, unknown>

export const PROFILES = 'Profiles'

export const asRecord = (value: unknown): Json | undefined =>
  typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Json) : undefined

export interface Choices {
  supportsOnlyIf?: boolean
  groups: SelectorGroup[]
  loading: boolean
  error?: string
}

/** The one that is saved, also when it is offered no more. */
export function withCurrent(groups: SelectorGroup[], value: string): SelectorGroup[] {
  if (!value || groups.some((group) => group.options.some((option) => option.value === value))) return groups
  return [{ label: 'Saved', options: [{ value, label: value.slice(value.indexOf(':') + 1) }] }, ...groups]
}

/**
 * The profiles and models a chat of its own can run as. `onDefault` hears the
 * one the latest schedule runs as, or the composer's.
 */
export function useChoices(host: Host, onDefault: (runsAs: string) => void): Choices {
  const [choices, setChoices] = useState<Choices>({ groups: [], loading: true })
  // Asked once for each opening of the editor.
  useEffect(() => {
    let current = true
    host.iii.call('cron::schedules::agents', {}).then(
      (answer) => {
        if (!current) return
        const raw = asRecord(answer)
        const options = (kind: 'profile' | 'model') => {
          const rows = raw?.[`${kind}s`]
          return (Array.isArray(rows) ? (rows as unknown[]) : []).flatMap((entry) => {
            const row = asRecord(entry)
            if (typeof row?.id !== 'string') return []
            const description = [row.description, row.provider].find((text): text is string => typeof text === 'string')
            return [
              { value: `${kind}:${row.id}`, label: typeof row.name === 'string' ? row.name : row.id, description },
            ]
          })
        }
        const groups = [
          { label: 'Models', options: options('model') },
          { label: PROFILES, options: options('profile') },
        ].filter((group) => group.options.length > 0)
        const none = groups.length === 0 ? 'No model could be found.' : undefined
        setChoices({
          groups,
          supportsOnlyIf: raw?.supports_only_if === true,
          loading: false,
          error: raw?.harness === false ? 'No harness is running, so no agent can start.' : none,
        })
        const last = asRecord(raw?.last)
        const known = groups.flatMap((group) => group.options.map((option) => option.value))
        const preferred = [`profile:${last?.profile}`, `model:${last?.model}`, `model:${host.chat?.composerModel?.()}`]
        const first = preferred.find((value) => known.includes(value))
        if (first) onDefault(first)
      },
      (error) => current && setChoices({ groups: [], loading: false, error: errorMessage(error) }),
    )
    return () => {
      current = false
    }
  }, [host])
  return choices
}

/** The titles of the chats that are there, by their id: empty for one without, and none for one not found. */
export function useChatTitles(host: Host, chats: readonly (string | undefined)[]): Record<string, string> {
  const [titles, setTitles] = useState<Record<string, string>>({})
  const wanted = [...new Set(chats)].filter(Boolean).join(' ')
  useEffect(() => {
    let current = true
    for (const session_id of wanted.split(' ').filter(Boolean))
      host.iii.call('session::get', { session_id }).then(
        (answer) => {
          const meta = asRecord(asRecord(answer)?.meta)
          if (!current || !meta) return
          setTitles((known) => ({ ...known, [session_id]: typeof meta.title === 'string' ? meta.title : '' }))
        },
        () => {},
      )
    return () => {
      current = false
    }
  }, [host, wanted])
  return titles
}
