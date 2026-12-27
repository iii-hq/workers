/** What Voice does on this engine at all: one switch each, and off means gone. */

import { type Host, StatusPanel, Switch } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useState } from 'react'
import { partsWith, patchConfig } from '../lib/config'
import type { DoctorResponse } from '../lib/types'
import { Fact, Facts, SectionCard } from './shared'

type Parts = NonNullable<DoctorResponse['parts']>

export const PARTS: ReadonlyArray<{ id: keyof Parts; label: string; hint: string }> = [
  { id: 'dictation', label: 'Dictation', hint: 'The microphone wherever you write, and its keys.' },
  { id: 'read_aloud', label: 'Read aloud', hint: 'The button under each reply, which begins at the text you marked in it.' },
  { id: 'voice_chat', label: 'Voice chat', hint: 'Talking with an agent, and hearing its answers while they are written.' },
]

/** A worker that says something else after this has it so: somebody else turned it back. */
const SETTLES_MS = 5_000

export function PartsCard({ host, parts, onChanged }: { host: Host; parts: Parts; onChanged: () => Promise<void> }) {
  const [busy, setBusy] = useState<keyof Parts | null>(null)
  /** What was pressed, until the worker says the same: it reads its settings a moment after they are written. */
  const [pressed, setPressed] = useState<{ id: keyof Parts; on: boolean } | null>(null)
  const heard = pressed !== null && parts[pressed.id] === pressed.on
  useEffect(() => {
    if (!pressed) return
    const timer = setTimeout(() => setPressed(null), heard ? 0 : SETTLES_MS)
    return () => clearTimeout(timer)
  }, [pressed, heard])
  const [error, setError] = useState<string | null>(null)
  const turn = async (id: keyof Parts, on: boolean) => {
    setBusy(id)
    setPressed({ id, on })
    setError(null)
    try {
      await patchConfig(host.iii, (current) => partsWith(current, id, on))
      await onChanged()
    } catch (err) {
      setPressed(null)
      setError(errorMessage(err))
    } finally {
      setBusy(null)
    }
  }
  return (
    <SectionCard title="What Voice does"
      description="For everybody on this engine. What is off is gone: no button, no key, no model in memory. What you chose below stays for when you turn it on again.">
      <Facts>
        {PARTS.map(({ id, label, hint }) => (
          <Fact key={id} label={label} hint={hint}>
            <Switch aria-label={label} checked={pressed?.id === id ? pressed.on : parts[id]} disabled={busy !== null}
              onChange={(event) => void turn(id, event.target.checked)} />
          </Fact>
        ))}
      </Facts>
      {error ? <StatusPanel variant="alert" headline="It was not changed" detail={error} /> : null}
    </SectionCard>
  )
}
