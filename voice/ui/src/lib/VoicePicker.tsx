/**
 * The voices of a service, by name, with search and a way to hear one before
 * it is chosen. The service's own list comes from `voice::voices::list`; a
 * voice it does not list can still be typed, by its id.
 */

import { type ExtensionIii, Selector, ShadcnButton } from '@iii-dev/console-ui'
import { Square, Volume2 } from '@iii-workers/icons'
import { useEffect, useMemo, useRef, useState } from 'react'
import { type Part, problemMessage, type VoiceEntry, voiceGroups, voicesList, voicesSample } from './choices'
import { PartLicense } from './PartLicense'
import { useBrowserPlayback } from './playback'

const SEARCH_AFTER_MS = 250
const PAGE = 100

export function VoicePicker({ iii, option, service, model, value, name, onChange, disabled, id }: {
  iii: ExtensionIii
  /** The option of `voice::choices::list` the voices belong to. */
  option: string
  service: string
  model?: string
  value: string
  /** The chosen voice's name, before its page is read. */
  name?: string
  onChange: (id: string, name: string, voice?: VoiceEntry) => void
  disabled?: boolean
  id?: string
}) {
  const [query, setQuery] = useState('')
  const [voices, setVoices] = useState<VoiceEntry[] | null>(null)
  const [more, setMore] = useState(false)
  const [program, setProgram] = useState<Part>()
  const [error, setError] = useState<string | null>(null)
  const known = useRef(new Map<string, VoiceEntry>())
  const { state, play, stop } = useBrowserPlayback()

  useEffect(() => {
    known.current.clear()
    setVoices(null)
  }, [option])

  useEffect(() => {
    let cancelled = false
    const timer = window.setTimeout(() => {
      voicesList(iii, { option, model: model || undefined, search: query.trim() || undefined, limit: PAGE })
        .then((page) => {
          if (cancelled) return
          for (const voice of page.voices) known.current.set(voice.id, voice)
          setVoices(page.voices)
          setMore(Boolean(page.next_cursor || page.more))
          setProgram(page.program)
          setError(null)
        })
        .catch((err: unknown) => {
          if (cancelled) return
          setVoices([])
          setError(problemMessage(err))
        })
    }, query ? SEARCH_AFTER_MS : 0)
    return () => {
      cancelled = true
      window.clearTimeout(timer)
    }
  }, [iii, option, model, query])

  const chosen = known.current.get(value)
  const groups = useMemo(() => {
    const listed = voiceGroups(voices ?? [], service)
    if (value && !(voices ?? []).some((voice) => voice.id === value)) {
      listed.unshift({ label: 'In use', options: [{ value, label: chosen?.name ?? name ?? value, description: undefined }] })
    }
    return listed
  }, [voices, service, value, chosen, name])
  const busy = state.phase === 'loading' || state.phase === 'speaking'
  const sample = chosen?.sample

  // A sample the service hosts costs nothing; without one the voice says a sentence.
  const hear = () => play(async () => sample?.url
    ? { url: sample.url }
    : voicesSample(iii, { option, voice: value, model: model || undefined }))

  return (
    <span className="voice-voice-picker">
      <span className="voice-choice">
        <Selector
          id={id}
          aria-label={`${service} voice`}
          className="voice-select"
          value={value || undefined}
          groups={groups}
          onChange={(next) => onChange(next, known.current.get(next)?.name ?? next, known.current.get(next))}
          query={query}
          onQueryChange={setQuery}
          shouldFilter={false}
          loading={voices === null}
          loadingMessage="Reading the voices…"
          error={error}
          emptyMessage="No voice by that name."
          placeholder="The service's own choice"
          searchPlaceholder="Search voices"
          allowEmpty
          emptyLabel="The service's own choice"
          onClear={() => onChange('', '')}
          onCreate={(typed) => onChange(typed.trim(), typed.trim())}
          createOptionLabel={(typed) => `Use the id "${typed}"`}
          disabled={disabled}
        />
        {value && sample ? (
          <ShadcnButton variant="secondary" size="sm" onClick={() => (busy ? stop() : void hear())}>
            {busy ? <Square /> : <Volume2 />}
            {busy ? 'Stop' : 'Hear it'}
          </ShadcnButton>
        ) : null}
      </span>
      {chosen?.needs_program ? <span className="voice-row-hint voice-warn">{chosen.needs_program}</span> : null}
      {chosen?.download_bytes && program ? <PartLicense part={program} /> : null}
      {sample?.spends && sample.says ? <span className="voice-row-hint">{sample.says}</span> : null}
      {more && !query ? <span className="voice-row-hint">There are more voices: search to find them.</span> : null}
      {state.phase === 'error' ? <span className="voice-row-hint voice-warn">{state.message}</span> : null}
    </span>
  )
}
