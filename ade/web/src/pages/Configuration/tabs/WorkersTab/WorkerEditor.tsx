import {
  type FocusEvent,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { Skeleton } from '@/components/ui/Skeleton'
import { configurationFormFamily } from '@/lib/configuration-family'
import {
  isExtConfigFormPending,
  useExtConfigForm,
  useUiAssetsStatus,
} from '@/lib/ui-slots'
import { cn } from '@/lib/utils'
import {
  SETTINGS_COLUMN,
  SettingsPageHeader,
} from '../../components/primitives'
import { isObjectSchema } from '../../lib/schema/guard'
import { type Path, pathToDomId, pathToPointer } from '../../lib/schema/path'
import { validateConfig } from '../../lib/schema/validate'
import {
  type ConfigurationSchemaView,
  isValueChanged,
  type JsonValue,
  MAX_SAVE_ATTEMPTS,
  type SetResponse,
} from './api'
import { ConflictNotice } from './ConflictNotice'
import { isDirty, jsonEqual } from './dirty'
import { EditorEmptyState } from './EmptyState'
import { parseSetError } from './errors'
import {
  useConfigurationValue,
  useReadForSave,
  useSetConfiguration,
} from './hooks'
import { mergeDraft, openConflicts, takeStored } from './merge'
import { describeReplaced, replacedValue, takeInReplaced } from './replaced'
import { SaveBar, type SaveStatus } from './SaveBar'
import { wt } from './typography'

interface WorkerEditorProps {
  entry: ConfigurationSchemaView
  onDirtyChange: (dirty: boolean) => void
  requestCloseSettings?: () => void
  /**
   * Drill-out affordance for the narrow (one-pane-at-a-time) flow: when
   * set, the header renders a ← back button that returns to the list.
   */
  onBack?: () => void
  /**
   * Inside another surface that titles it (a picker page): no header, and
   * the form takes that surface's width instead of the settings column.
   */
  embedded?: boolean
  /** A save landed; receives the stored value. */
  onSaved?: (value: JsonValue) => void
}

/**
 * Editor shell for a worker configuration entry. Loads the raw value
 * (templates preserved), hands the schema + value to the worker-owned form,
 * and owns the save lifecycle (mutation + status + dirty tracking + error
 * mapping). Every entry requires a registered form; the schema validates the
 * draft but never generates a visual fallback.
 *
 * Draft state: the editor holds the working copy locally so field edits
 * are responsive (no round-trip per keystroke). `stored` is the entry as last
 * read. When a newer one lands (a save, an edit from an agent, a terminal or
 * another device), what the operator changed goes on top of it, and Save
 * reads the entry once more before it writes. A setting changed on both
 * sides is shown with both values, and Save waits for the choice.
 *
 * Error mapping: server-side validation errors from `configuration::set`
 * come back as strings; `parseSetError` extracts a JSON Pointer when
 * possible. We hand the pointer→message map to the custom form so fields can
 * render errors inline, and always show the message in the save bar.
 *
 * Dirty flag: emitted up via `onDirtyChange` so the Configuration shell
 * can intercept tab switches and worker selection with the same
 * `useUnsavedGuard` instance that owns the `beforeunload` listener.
 */
export function WorkerEditor({
  entry,
  onDirtyChange,
  requestCloseSettings,
  onBack,
  embedded = false,
  onSaved,
}: WorkerEditorProps) {
  const valueQuery = useConfigurationValue(entry.id)
  const setMutation = useSetConfiguration(entry.id)
  const readForSave = useReadForSave()
  // Injectable-UI configForms slot: a worker-registered form replaces the
  // FORM REGION only — the save lifecycle below stays host-owned either way.
  const formFamily = configurationFormFamily(entry)
  // An explicitly registered runtime-id form wins. Most workers register a
  // stable family form and advertise that family through metadata.ui_form so
  // instances renamed with III_CONFIG_NAME still receive the same UI.
  const formOverride = useExtConfigForm(entry.id, formFamily)
  const uiAssetsStatus = useUiAssetsStatus()
  const isFormOverrideLoading = isExtConfigFormPending(
    uiAssetsStatus,
    formOverride,
  )

  // A transition can commit after an urgent close request. Give every
  // draft (including resets) an identity so the close can wait for it.
  const [committed, setCommitted] = useState<{ value: JsonValue }>()
  const latestDraft = useRef<typeof committed>(undefined)
  const setDraft = useCallback((value: JsonValue) => {
    const next = { value }
    latestDraft.current = next
    setCommitted(next)
  }, [])
  const draft = committed?.value
  // The entry as last read: what the draft is compared with.
  const [stored, setStored] = useState<JsonValue>()
  const latestStored = useRef<JsonValue>(undefined)
  const [conflicts, setConflicts] = useState<Path[]>([])
  const latestConflicts = useRef<Path[]>([])
  const updateConflicts = useCallback((next: Path[]) => {
    latestConflicts.current = next
    setConflicts(next)
  }, [])
  const [status, setStatus] = useState<SaveStatus>({ kind: 'idle' })
  const [errors, setErrors] = useState<Map<string, string>>(new Map())

  // Take a newer stored value: the first one seeds the draft, a later one
  // goes under the operator's edits. Returns the draft to write and every
  // conflict still open, also one an earlier read found.
  const rebase = useCallback(
    (next: JsonValue) => {
      const base = latestStored.current
      const current = latestDraft.current
      latestStored.current = next
      setStored(next)
      if (base === undefined || current === undefined) {
        setDraft(next)
        return { value: next, conflicts: [] }
      }
      const merged = mergeDraft(base, current.value, next)
      const open = openConflicts(
        latestConflicts.current,
        merged.conflicts,
        merged.value,
        next,
      )
      setDraft(merged.value)
      updateConflicts(open)
      return { value: merged.value, conflicts: open }
    },
    [setDraft, updateConflicts],
  )

  // A read that crosses a write may show the entry from before it, which
  // would pass for a change from elsewhere: it waits for the write to end.
  const writing = useRef(false)
  const [failedWrites, setFailedWrites] = useState(0)
  // `dataUpdatedAt`: a read counts also when the cache held that value
  // already. `failedWrites`: what landed during the write is due then.
  useEffect(() => {
    void valueQuery.dataUpdatedAt
    void failedWrites
    if (valueQuery.data === undefined || writing.current) return
    const changed = !jsonEqual(latestStored.current, valueQuery.data)
    rebase(valueQuery.data)
    if (changed) {
      // A failed save keeps its message: this read says nothing about it.
      setStatus((cur) => (cur.kind === 'saved' ? { kind: 'idle' } : cur))
    }
  }, [rebase, valueQuery.data, valueQuery.dataUpdatedAt, failedWrites])

  const dirty = useMemo(
    () => isDirty(stored ?? null, draft ?? null),
    [stored, draft],
  )
  // An edit in the form can settle a conflict too.
  const unresolved = useMemo(
    () =>
      draft === undefined || stored === undefined
        ? []
        : openConflicts(conflicts, [], draft, stored),
    [conflicts, draft, stored],
  )

  // Client-side schema validation that mirrors the engine: env templates are
  // resolved/coerced before type-checking (so `${PORT:3111}` validates as an
  // integer), while a defaultless `${VAR}` is left for the runtime to resolve.
  // Derived from the live draft, so it can never go stale — unlike the server
  // `errors` below, which are cleared on edit.
  const clientErrors = useMemo(
    () =>
      draft === undefined || !isObjectSchema(entry.schema)
        ? new Map<string, string>()
        : validateConfig(draft, entry.schema),
    [draft, entry.schema],
  )

  // Client errors layer on top of any server error (client is always fresh).
  const displayErrors = useMemo(() => {
    const merged = new Map(errors)
    for (const [pointer, message] of clientErrors) merged.set(pointer, message)
    return merged
  }, [errors, clientErrors])

  // A root-level ('') validation error can't attach to any field; surface it
  // near the save bar so a disabled Save button always has a visible reason.
  const rootError = displayErrors.get('')
  const fullForm = formOverride?.layout === 'full'

  // Nothing unsaved any more: a word about unsaved changes is over for good.
  useEffect(() => {
    if (dirty) return
    setStatus((cur) =>
      cur.kind === 'warning' && cur.onlyWhileDirty ? { kind: 'idle' } : cur,
    )
  }, [dirty])

  // Bubble dirty changes up so the page shell can gate navigation.
  useEffect(() => {
    onDirtyChange(dirty)
  }, [dirty, onDirtyChange])

  // A form may call onChange and request a close in the same event. Wait
  // until the effect above has reported the latest draft to the guard.
  const [closeRequested, setCloseRequested] = useState(false)
  const queueSettingsClose = useCallback(() => setCloseRequested(true), [])
  useEffect(() => {
    if (!closeRequested || committed !== latestDraft.current) return
    setCloseRequested(false)
    requestCloseSettings?.()
  }, [closeRequested, committed, requestCloseSettings])

  useEffect(() => {
    if (draft === undefined) return
    const focusLinkedField = () => {
      const path = fieldPathFromHash(entry.id)
      if (!path) return
      const target = document.getElementById(pathToDomId(path))
      if (!target) return
      target.scrollIntoView({ block: 'center' })
      target.focus({ preventScroll: true })
    }
    const id = window.requestAnimationFrame(focusLinkedField)
    window.addEventListener('hashchange', focusLinkedField)
    return () => {
      window.cancelAnimationFrame(id)
      window.removeEventListener('hashchange', focusLinkedField)
    }
  }, [draft, entry.id])

  // Unmount cleanup: tell the shell we're no longer dirty when the
  // editor goes away (e.g. switching workers). Without this, the dirty
  // flag could persist into the next mount's first frame and block the
  // very navigation that triggered the unmount.
  useEffect(() => {
    return () => onDirtyChange(false)
  }, [onDirtyChange])

  const handleDraftChange = useCallback(
    (next: JsonValue) => {
      setDraft(next)
      // Clear previous errors on edit so a stale validation message
      // doesn't linger past the fix.
      setErrors((cur) => (cur.size === 0 ? cur : new Map()))
      setStatus((cur) =>
        cur.kind === 'error' || cur.kind === 'saved' ? { kind: 'idle' } : cur,
      )
    },
    [setDraft],
  )

  const handleReset = useCallback(() => {
    if (latestStored.current === undefined) return
    setDraft(latestStored.current)
    updateConflicts([])
    setErrors(new Map())
    setStatus({ kind: 'idle' })
  }, [setDraft, updateConflicts])

  const settle = useCallback(
    (path: Path) => {
      const pointer = pathToPointer(path)
      updateConflicts(
        latestConflicts.current.filter(
          (other) => pathToPointer(other) !== pointer,
        ),
      )
    },
    [updateConflicts],
  )

  // Typing the saved value settles a conflict for good, but only once the
  // field is left: `95` passes `9` on the way.
  const settleTyped = useCallback(
    (event: FocusEvent) => {
      // Another window came to the front; the field keeps the keyboard.
      if (event.target === document.activeElement) return
      const current = latestDraft.current
      const saved = latestStored.current
      const open = latestConflicts.current
      if (open.length === 0 || !current || saved === undefined) return
      updateConflicts(openConflicts(open, [], current.value, saved))
    },
    [updateConflicts],
  )

  const handleTakeStored = useCallback(
    (path: Path) => {
      const current = latestDraft.current
      if (!current || latestStored.current === undefined) return
      handleDraftChange(takeStored(current.value, latestStored.current, path))
      settle(path)
    },
    [handleDraftChange, settle],
  )

  const handleSave = useCallback(async () => {
    if (draft === undefined || unresolved.length > 0) return
    // Defensive: the Save button is disabled while client errors exist, but
    // guard here too in case a draft change races the click.
    if (clientErrors.size > 0) {
      setStatus({
        kind: 'error',
        message:
          clientErrors.get('') ?? 'fix the validation errors before saving',
      })
      return
    }
    setStatus({ kind: 'saving' })
    setErrors(new Map())
    try {
      let read: JsonValue
      let merged: ReturnType<typeof rebase>
      let response: SetResponse
      for (let attempt = 1; ; attempt++) {
        read = await readForSave(entry.id)
        merged = rebase(read)
        if (merged.conflicts.length > 0) {
          setStatus({ kind: 'idle' })
          return
        }
        // Two changes that are fine alone can be invalid together. The form
        // shows the merged draft, so its own errors say what to fix.
        if (
          isObjectSchema(entry.schema) &&
          validateConfig(merged.value, entry.schema).size > 0
        ) {
          setStatus({
            kind: 'error',
            message:
              'these settings do not fit together any more, check the marked ones',
          })
          return
        }
        writing.current = true
        try {
          response = await setMutation.mutateAsync({
            id: entry.id,
            value: merged.value,
            expected: read,
          })
          break
        } catch (err) {
          // Somebody saved between the read and the write: merge with that.
          if (attempt >= MAX_SAVE_ATTEMPTS || !isValueChanged(err)) throw err
        } finally {
          writing.current = false
        }
      }
      // This write is no change from elsewhere: what was typed while it ran
      // stays, on top of it.
      latestStored.current = merged.value
      rebase(response.new_value)
      // This engine saved over somebody: what they changed goes into the
      // form, and the operator is told.
      let warning: SaveStatus | undefined
      const replaced = replacedValue(response, read)
      const current = latestDraft.current
      if (replaced !== undefined && current) {
        const written = response.new_value
        const form = takeInReplaced(read, written, replaced, current.value)
        setDraft(form)
        warning = describeReplaced({
          read,
          written,
          replaced,
          form,
          schema: isObjectSchema(entry.schema) ? entry.schema : null,
        })
      }
      setStatus(warning ?? { kind: 'saved', savedAtMs: Date.now() })
      onSaved?.(response.new_value)
    } catch (err) {
      setFailedWrites((count) => count + 1)
      const parsed = parseSetError(err)
      setStatus({ kind: 'error', message: parsed.message })
      if (parsed.pointer) {
        setErrors(new Map([[parsed.pointer, parsed.message]]))
      }
    }
  }, [
    draft,
    unresolved,
    clientErrors,
    entry.id,
    entry.schema,
    rebase,
    readForSave,
    setDraft,
    setMutation,
    onSaved,
  ])

  return (
    <section
      className="flex min-h-0 min-w-0 flex-1 flex-col"
      aria-label={`configuration ${entry.id}`}
      onBlur={settleTyped}
    >
      <div
        className={cn(
          // A full-layout form fills the column and may own its scroll; the
          // column still scrolls for one that does not.
          'flex flex-1 min-h-0 min-w-0 flex-col overflow-y-auto overscroll-contain',
        )}
      >
        {embedded ? null : (
          <EditorHeader entry={entry} dirty={dirty} onBack={onBack} />
        )}
        {valueQuery.isLoading ? <EditorLoading embedded={embedded} /> : null}
        {/* A later read that fails must not take the edits away. */}
        {valueQuery.isError && draft === undefined ? (
          <EditorError
            embedded={embedded}
            message={
              (valueQuery.error as Error)?.message ?? 'failed to load value'
            }
          />
        ) : null}
        {!valueQuery.isLoading && draft !== undefined ? (
          isFormOverrideLoading ? (
            <EditorLoading embedded={embedded} />
          ) : formOverride ? (
            <>
              <div
                className={cn(
                  'w-full min-w-0',
                  fullForm
                    ? 'flex flex-1 min-h-0 flex-col'
                    : embedded
                      ? 'px-4 pb-4'
                      : cn(SETTINGS_COLUMN, 'px-5 pt-4 pb-16 @3xl:px-14'),
                )}
              >
                <formOverride.component
                  id={entry.id}
                  schema={isObjectSchema(entry.schema) ? entry.schema : null}
                  value={draft}
                  onChange={handleDraftChange}
                  requestCloseSettings={
                    requestCloseSettings ? queueSettingsClose : undefined
                  }
                  errors={displayErrors}
                  focusField={fieldPathFromHash(entry.id)?.map(String)}
                />
                {rootError ? (
                  <p
                    className={cn(
                      wt.bodySm,
                      'text-destructive',
                      fullForm
                        ? 'shrink-0 border-t border-border px-4 py-3 '
                        : 'mt-4',
                    )}
                    role="alert"
                  >
                    {rootError}
                  </p>
                ) : null}
              </div>
              <SaveBar
                dirty={dirty}
                status={status}
                onSave={() => void handleSave()}
                onReset={handleReset}
                saveDisabled={clientErrors.size > 0 || unresolved.length > 0}
              >
                {stored !== undefined ? (
                  <ConflictNotice
                    conflicts={unresolved}
                    draft={draft}
                    stored={stored}
                    schema={isObjectSchema(entry.schema) ? entry.schema : null}
                    disabled={status.kind === 'saving'}
                    onKeepMine={settle}
                    onTakeStored={handleTakeStored}
                  />
                ) : null}
              </SaveBar>
            </>
          ) : (
            <EditorEmptyState
              title="Worker settings interface unavailable"
              description={
                embedded
                  ? 'This worker has not loaded a custom configuration interface. Start or enable it, then reopen this page.'
                  : 'This worker has not loaded a custom configuration interface. Start or enable it, then reopen settings.'
              }
              className={embedded ? 'bg-transparent py-8' : undefined}
            />
          )
        ) : null}
      </div>
    </section>
  )
}

/**
 * The settings pane's top bar — identity (name, dirty dot, id crumb,
 * description) plus the drill-out back button in the narrow flow and the
 * dialog's close control.
 */
export function EditorHeader({
  entry,
  dirty = false,
  onBack,
}: {
  entry: ConfigurationSchemaView
  dirty?: boolean
  onBack?: () => void
}) {
  return (
    <SettingsPageHeader
      title={entry.name || entry.id}
      titleAside={
        <>
          {dirty ? (
            <span
              className="size-1.5 shrink-0 rounded-full bg-foreground"
              title="unsaved changes"
              aria-hidden
            />
          ) : null}
          <p
            data-keep-mono
            className="truncate font-mono text-sm leading-5 text-ink-ghost"
          >
            {entry.id}
          </p>
        </>
      }
      description={entry.description || undefined}
      onBack={onBack}
    />
  )
}

function EditorLoading({ embedded = false }: { embedded?: boolean }) {
  return (
    <div
      className={cn(
        'w-full space-y-4',
        embedded
          ? 'px-4 py-2'
          : cn(SETTINGS_COLUMN, 'px-5 pt-4 pb-16 @3xl:px-14'),
      )}
    >
      <Skeleton className="h-5 w-40" />
      <Skeleton className="h-9 w-full" />
      <Skeleton className="h-9 w-full" />
      <Skeleton className="h-5 w-24 mt-6" />
      <Skeleton className="h-9 w-full" />
    </div>
  )
}

function EditorError({
  message,
  embedded = false,
}: {
  message: string
  embedded?: boolean
}) {
  return (
    <div
      className={cn(
        'w-full',
        embedded
          ? 'px-4 py-2'
          : cn(SETTINGS_COLUMN, 'px-5 pt-4 pb-16 @3xl:px-14'),
      )}
    >
      <p className={cn(wt.bodySm, 'text-destructive')}>{message}</p>
    </div>
  )
}

function fieldPathFromHash(workerId: string): Path | null {
  if (typeof window === 'undefined') return null
  const encodedWorkerId = encodeURIComponent(workerId)
  const prefixes = [
    `#/configuration/workers/${encodedWorkerId}/`,
    `#/workers/configuration/${encodedWorkerId}/`,
  ]
  const prefix = prefixes.find((p) => window.location.hash.startsWith(p))
  if (!prefix) return null
  const rest = window.location.hash.slice(prefix.length)
  const path = rest
    .split('/')
    .filter(Boolean)
    .map((segment) => decodeURIComponent(segment))
  return path.length > 0 ? path : null
}
