/**
 * The value workspace: one scope/key's JSON value in the console's shared
 * Monaco editor (CodeEditor from @iii-dev/console-ui — never bundle an
 * editor into a worker asset), under a stable document header (identity
 * crumb, dirty dot, revert/save) and over a status bar.
 *
 * Live semantics (the selected scope’s `state::on-changed` observer, filtered to
 * this entry): a clean editor applies server changes in place; an editor
 * with unsaved edits is never clobbered — a banner offers the new value
 * instead. A delete keeps the draft and warns that saving recreates the key.
 *
 * The browser remounts this component per scope/key (React key), so all
 * state here is entry-local. Unsaved edits are reported up through
 * `onDirtyChange` so column navigation can ask before discarding them.
 */

import {
  Button,
  CodeEditor,
  type Host,
  IconButton,
  KeyCombo,
  type PageCommandsApi,
  Skeleton,
  StatusBar,
  StatusDot,
  StatusPanel,
} from '@iii-dev/console-ui'
import { errorMessage, formatBytes } from '@iii-dev/console-ui/format'
import { ArrowLeft, Trash2 } from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { type Subscribe, useStateEvents } from '../lib/events'

export function ValueEditor({
  host,
  scope,
  itemKey,
  subscribe,
  writable,
  missing,
  listError,
  retryLists,
  narrow,
  onBack,
  onDirtyChange,
  onRequestDelete,
  commands,
}: {
  host: Host
  scope: string
  itemKey: string
  writable: boolean
  missing: boolean
  listError: string | null
  retryLists: () => void
  subscribe: Subscribe
  narrow: boolean
  onBack: () => void
  onDirtyChange: (dirty: boolean) => void
  /** Asks the browser to confirm and delete this key. */
  onRequestDelete?: () => void
  commands?: PageCommandsApi
}) {
  const [stored, setStored] = useState<{ loaded: boolean; value: unknown }>({
    loaded: false,
    value: null,
  })
  const [loadError, setLoadError] = useState<string | null>(null)
  const [draft, setDraft] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  const [savedFlash, setSavedFlash] = useState(false)
  const [liveAt, setLiveAt] = useState<number | null>(null)
  const [saveError, setSaveError] = useState<string | null>(null)
  const [serverNotice, setServerNotice] = useState<
    { value: unknown } | null
  >(null)
  const storedRef = useRef(stored)
  storedRef.current = stored
  const draftRef = useRef(draft)
  draftRef.current = draft
  const [fresh, setFresh] = useState(false)
  const pending = useRef<{ again: boolean; beforeSave: boolean } | null>(null)
  useEffect(() => {
    if (!savedFlash) return
    const timer = window.setTimeout(() => setSavedFlash(false), 2400)
    return () => window.clearTimeout(timer)
  }, [savedFlash])

  const load = useCallback(function read() {
    if (pending.current) {
      pending.current.again = true
      return
    }
    const current = { again: false, beforeSave: false }
    pending.current = current
    host.iii
      .call<unknown>('state::get', { scope, key: itemKey })
      .then((value) => {
        if (current !== pending.current || current.beforeSave) return
        setFresh(true)
        setLoadError(null)
        const previous = storedRef.current
        const text = JSON.stringify(value ?? null, null, 2)
        const changed = previous.loaded && JSON.stringify(previous.value ?? null, null, 2) !== text
        if (changed && draftRef.current !== null && draftRef.current !== text) {
          setServerNotice({ value })
        } else {
          if (changed) setLiveAt(Date.now())
          setStored({ loaded: true, value })
          setServerNotice(null)
        }
      })
      .catch((err: unknown) => {
        if (current !== pending.current || current.beforeSave) return
        setFresh(false)
        setLoadError(errorMessage(err))
      })
      .finally(() => {
        if (current !== pending.current) return
        pending.current = null
        if (current.again || current.beforeSave) read()
      })
  }, [host, scope, itemKey])
  useEffect(() => {
    setFresh(false)
    setLoadError(null)
    load()
    return () => {
      pending.current = null
    }
  }, [load])
  const canWrite = writable && fresh && !loadError

  const storedText = stored.loaded
    ? JSON.stringify(stored.value ?? null, null, 2)
    : ''
  const text = draft ?? storedText
  // GET returns null for both a missing key and a stored JSON null.
  const matches = draft === storedText && (draft !== 'null' || (writable && !missing))
  const dirty = draft !== null && !matches
  useEffect(() => {
    if (fresh && matches) setDraft(null)
  }, [fresh, matches])

  const onDirtyChangeRef = useRef(onDirtyChange)
  onDirtyChangeRef.current = onDirtyChange
  useEffect(() => {
    onDirtyChangeRef.current(dirty)
  }, [dirty])
  // Unmount (back, scope switch, page close) always releases the guard.
  useEffect(() => () => onDirtyChangeRef.current(false), [])

  useStateEvents(subscribe, (e) => {
    // Only the store can order a change against a state::get result.
    if (e.scope === scope && e.key === itemKey) load()
  })

  // The transient "updated live" note fades back to the default hint.
  useEffect(() => {
    if (liveAt === null) return
    const timer = window.setTimeout(() => setLiveAt(null), 4000)
    return () => window.clearTimeout(timer)
  }, [liveAt])

  let parseError: string | null = null
  if (dirty) {
    try {
      JSON.parse(text)
    } catch (err) {
      parseError = errorMessage(err)
    }
  }

  const save = useCallback(async () => {
    if (!canWrite || saving) return
    setSaveError(null)
    let parsed: unknown
    try {
      parsed = JSON.parse(text)
    } catch {
      return
    }
    setSaving(true)
    try {
      await host.iii.call('state::set', {
        scope,
        key: itemKey,
        value: parsed,
      })
      if (pending.current) pending.current.beforeSave = true
      setStored({ loaded: true, value: parsed })
      setDraft((current) => (current === text ? null : current))
      setServerNotice(null)
      setSavedFlash(true)
    } catch (err) {
      setSaveError(errorMessage(err))
    } finally {
      setSaving(false)
    }
  }, [host, scope, itemKey, text, saving, canWrite])

  // Surfaces the existing ⌘S handler in ⌘K too; the raw keydown below stays
  // so the shortcut still works while the caret is inside Monaco.
  useEffect(
    () =>
      commands?.register([
        {
          id: 'save',
          title: 'Save',
          detail: 'Write this value back with state::set',
          keywords: ['state::set', 'write'],
          shortcut: 'Mod+S',
          firesWhileTyping: true,
          enabled: () => canWrite && dirty && !parseError,
          run: () => void save(),
        },
      ]),
    [commands, canWrite, dirty, parseError, save],
  )

  const loadLatest = useCallback(() => {
    if (!serverNotice) return
    setStored({ loaded: true, value: serverNotice.value ?? null })
    setDraft(null)
    setServerNotice(null)
    setLiveAt(Date.now())
  }, [serverNotice])

  const onWorkspaceKeyDown = (e: React.KeyboardEvent) => {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
      e.preventDefault()
      if (dirty && !parseError) void save()
    }
  }

  const lines = stored.loaded ? text.split('\n').length : 0
  const bytes = stored.loaded ? new Blob([text]).size : 0
  const saveStatus = saving
    ? 'saving…'
    : savedFlash
      ? 'saved'
      : dirty
        ? 'unsaved'
        : ''

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: shortcut relay (⌘S saves) around real controls
    <div className="state-ui-doc-inner" onKeyDown={onWorkspaceKeyDown}>
      <header className="state-ui-doc-head">
        {narrow ? (
          <IconButton label={`back to ${scope}`} onClick={onBack}>
            <ArrowLeft size={16} aria-hidden />
          </IconButton>
        ) : null}
        <div className="state-ui-doc-identity">
          <span className="state-ui-doc-name" title={`${scope} / ${itemKey}`}>
            <span className="txt">{itemKey}</span>
            {dirty ? <StatusDot tone="accent" title="unsaved changes" /> : null}
          </span>
          {!narrow ? (
            <span className="state-ui-doc-crumb">
              {scope} / {itemKey}
            </span>
          ) : null}
        </div>
        <div className="state-ui-save-area">
          <span className="state-ui-save-note" aria-live="polite">
            {canWrite ? saveStatus : loadError || listError ? 'Update failed' : 'Updating…'}
          </span>
          {dirty && !saving ? (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => {
                setDraft(null)
                setSaveError(null)
              }}
            >
              revert
            </Button>
          ) : null}
          <Button
            variant="primary"
            size="sm"
            disabled={!canWrite || !dirty || !!parseError || saving}
            onClick={() => void save()}
          >
            {saving ? 'saving…' : 'save'}
          </Button>
          {onRequestDelete ? (
            <IconButton label="Delete key" disabled={!canWrite} onClick={onRequestDelete}>
              <Trash2 size={16} aria-hidden />
            </IconButton>
          ) : null}
        </div>
      </header>

      {listError ? (
        <StatusPanel
          variant="alert"
          className="state-ui-banner"
          headline="The scope or key list could not be loaded."
          detail={listError}
          action={<Button variant="ghost" size="sm" onClick={retryLists}>Retry lists</Button>}
        />
      ) : null}

      {missing ? (
        <StatusPanel
          variant="warn"
          role="status"
          className="state-ui-banner"
          headline="This key was deleted on the server — saving recreates it."
        />
      ) : null}

      {!missing && serverNotice ? (
        <StatusPanel
          variant="warn"
          role="status"
          className="state-ui-banner"
          headline="This value changed on the server while you were editing."
          action={
            <Button variant="ghost" size="sm" disabled={!canWrite} onClick={loadLatest}>
              load latest (discards your draft)
            </Button>
          }
        />
      ) : null}

      {saveError ? (
        <StatusPanel
          variant="alert"
          role="alert"
          className="state-ui-banner"
          headline="state::set failed."
          detail={saveError}
          action={
            <>
              <Button variant="ghost" size="sm" disabled={!canWrite} onClick={() => void save()}>
                retry
              </Button>
              <Button variant="ghost" size="sm" onClick={() => setSaveError(null)}>
                dismiss
              </Button>
            </>
          }
        />
      ) : null}

      {loadError ? (
        <StatusPanel
          variant="alert"
          className="state-ui-error-panel"
          headline={`${scope} / ${itemKey} could not be loaded.`}
          detail={loadError}
          action={
            <Button variant="ghost" size="sm" onClick={load}>
              retry
            </Button>
          }
        />
      ) : !stored.loaded ? (
        <div className="state-ui-doc-loading" aria-hidden>
          {[40, 90, 75, 30].map((w) => (
            <Skeleton key={w} className="state-ui-skel" style={{ width: `${w}%` }} />
          ))}
        </div>
      ) : (
        <>
          <div className="state-ui-doc-body">
            <CodeEditor
              value={text}
              onChange={(next) => setDraft(next)}
              language="json"
              className="state-ui-code"
              aria-label={`JSON value for ${scope}/${itemKey}`}
              placeholder="null"
            />
          </div>
          <StatusBar
            as="footer"
            className="state-ui-statusbar"
            end={
              parseError ? (
                <span className="state-ui-status alert" title={parseError}>
                  invalid JSON — {parseError}
                </span>
              ) : dirty ? (
                <span className="state-ui-status">
                  <KeyCombo binding="Mod+S" /> saves
                </span>
              ) : liveAt ? (
                <span className="state-ui-status ok">updated live</span>
              ) : (
                <span className="state-ui-status">all changes saved</span>
              )
            }
          >
            <span>json</span>
            <span>
              {lines} line{lines === 1 ? '' : 's'}
            </span>
            <span>{formatBytes(bytes)}</span>
          </StatusBar>
        </>
      )}
    </div>
  )
}
