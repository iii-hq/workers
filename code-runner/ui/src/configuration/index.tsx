/**
 * Deliberate configuration form for the `code-runner` entry, registered
 * through `host.configForms` and rendered inside global Settings.
 *
 * The form edits the working draft via `onChange`; dirty tracking,
 * save/reset, and error mapping stay host-owned (the console's SaveBar
 * below the form drives `configuration::set`). Mirrors CodeRunnerConfig
 * (workers/code-runner/src/config.rs) and its reload split: the output caps
 * and timeouts hot-apply on save, everything else is captured when the
 * engines boot and applies at the next worker restart — each section says
 * which it is, so an operator knows what to expect from the save.
 */

import { Badge, Checkbox, type ConfigFormProps, Input, type JsonValue, StatusPanel } from '@iii-dev/console-ui'
import { useEffect, useRef } from 'react'

type JsonObject = { [key: string]: JsonValue }

const DEFAULTS = {
  max_runtimes: 32,
  default_timeout_ms: 5000,
  max_timeout_ms: 30000,
  idle_ttl_secs: 900,
  heap_mb: 128,
  external_mb: 64,
  scratch_mb: 8,
  scratch_files: 64,
  max_result_bytes: 32768,
  max_stream_bytes: 16384,
} as const

function asObject(v: JsonValue | undefined): JsonObject {
  return v && typeof v === 'object' && !Array.isArray(v) ? { ...v } : {}
}

function numberOr(v: JsonValue | undefined, fallback: number): number {
  return typeof v === 'number' ? v : fallback
}

/** "32768 → ≈32 KiB (~8k tokens)"; the caps exist to stop context flooding,
 * so the token order of magnitude is the number an operator actually wants. */
function bytesHint(bytes: number): string {
  if (bytes === 0) return 'No limit'
  const kib = bytes / 1024
  const tokens = Math.round(bytes / 4 / 100) * 100
  const kibLabel = Number.isInteger(kib) ? String(kib) : kib.toFixed(1)
  return `≈${kibLabel} KiB (~${tokens >= 1000 ? `${Math.round(tokens / 100) / 10}k` : tokens} tokens)`
}

export function CodeRunnerConfigForm(props: ConfigFormProps) {
  const value = asObject(props.value)

  const setNumber = (field: keyof typeof DEFAULTS, raw: string) => {
    const next = { ...value }
    if (raw.trim() === '') delete next[field]
    else {
      const n = Number(raw)
      if (!Number.isInteger(n) || n < 0) return
      next[field] = n
    }
    props.onChange(next)
  }

  const numberField = (field: keyof typeof DEFAULTS, label: string, hint?: string) => (
    <div className="cr-cfg-field">
      <label htmlFor={`cr-cfg-${field}`}>{label}</label>
      <Input
        id={`cr-cfg-${field}`}
        data-field={field}
        className="cr-cfg-input"
        type="number"
        min={0}
        placeholder={String(DEFAULTS[field])}
        value={typeof value[field] === 'number' ? String(value[field]) : ''}
        onChange={(next) => setNumber(field, next)}
      />
      {hint ? <span className="hint">{hint}</span> : null}
    </div>
  )

  // Deep-link focus (`#/configuration/workers/code-runner/<field>`): each
  // explicit form owns the field markup, so it also honors `focusField`.
  const rootRef = useRef<HTMLDivElement | null>(null)
  useEffect(() => {
    const field = props.focusField?.[0]
    if (!field || !rootRef.current) return
    // CSS.escape: the field name rides in on the URL fragment, and an
    // unescaped `"` or `]` makes querySelector throw during commit —
    // unmounting the whole form instead of skipping the focus.
    const target = rootRef.current.querySelector<HTMLElement>(`[data-field="${CSS.escape(field)}"]`)
    target?.focus()
    target?.scrollIntoView({ block: 'center' })
  }, [props.focusField])

  const resultBytes = numberOr(value.max_result_bytes, DEFAULTS.max_result_bytes)
  const streamBytes = numberOr(value.max_stream_bytes, DEFAULTS.max_stream_bytes)
  const footprintMb =
    numberOr(value.max_runtimes, DEFAULTS.max_runtimes) * numberOr(value.scratch_mb, DEFAULTS.scratch_mb)

  return (
    <div className="cr-cfg-form" ref={rootRef}>
      <div className="cr-cfg-section">
        <span className="cr-cfg-section-title">
          Output limits <Badge variant="accent">Applies on save</Badge>
        </span>
        <span className="hint">Output over a limit is cut short. 0 turns a limit off.</span>
        {numberField('max_result_bytes', 'Max result size (bytes)', bytesHint(resultBytes))}
        {numberField('max_stream_bytes', 'Max stdout or stderr size (bytes)', bytesHint(streamBytes))}
      </div>

      <div className="cr-cfg-section">
        <span className="cr-cfg-section-title">
          Agent guidance <Badge variant="accent">Applies on save</Badge>
        </span>
        <Checkbox
          id="cr-cfg-inject_guidance"
          data-field="inject_guidance"
          checked={value.inject_guidance !== false}
          onChange={(e) => props.onChange({ ...value, inject_guidance: e.target.checked })}
          label="Add code-runner tips to agent prompts"
        />
      </div>

      <div className="cr-cfg-section">
        <span className="cr-cfg-section-title">
          Timeouts <Badge variant="accent">Applies on save</Badge>
        </span>
        {numberField('default_timeout_ms', 'Default timeout (ms)', 'Used when a run sets none.')}
        {numberField('max_timeout_ms', 'Max timeout (ms)', 'Longer requests are capped to this.')}
      </div>

      <div className="cr-cfg-section">
        <span className="cr-cfg-section-title">
          Runtimes and memory <Badge>Applies after restart</Badge>
        </span>
        {numberField('max_runtimes', 'Max live runtimes')}
        {numberField('idle_ttl_secs', 'Idle timeout (seconds)', 'Unused runtimes stop after this.')}
        {numberField('heap_mb', 'Heap per Node.js runtime (MiB)')}
        {numberField('external_mb', 'Off-heap per Node.js runtime (MiB)', 'Memory for ArrayBuffers.')}
      </div>

      <div className="cr-cfg-section">
        <span className="cr-cfg-section-title">
          Scratch space <Badge>Applies after restart</Badge>
        </span>
        <span className="hint">Node.js only. Python has a fixed limit.</span>
        {numberField(
          'scratch_mb',
          'Scratch per Node.js runtime (MiB)',
          `Up to ${footprintMb} MiB in total, often held in RAM. 0 turns scratch off.`,
        )}
        {numberField('scratch_files', 'Max files per scratch folder')}
        <div className="cr-cfg-field">
          <label htmlFor="cr-cfg-scratch_root">Scratch folder</label>
          <Input
            id="cr-cfg-scratch_root"
            data-field="scratch_root"
            className="cr-cfg-input"
            type="text"
            placeholder="/var/lib/iii/code-runner"
            value={typeof value.scratch_root === 'string' ? value.scratch_root : ''}
            onChange={(next) => {
              const draft = { ...value }
              if (next === '') delete draft.scratch_root
              else draft.scratch_root = next
              props.onChange(draft)
            }}
          />
          <span className="hint">Empty uses the system temp folder.</span>
        </div>
      </div>

      {props.errors && props.errors.size > 0 ? (
        <StatusPanel
          variant="alert"
          headline={[...props.errors.entries()].map(([pointer, message]) => (
            <div key={pointer}>
              {pointer ? `${pointer}: ` : ''}
              {message}
            </div>
          ))}
        />
      ) : null}
    </div>
  )
}
