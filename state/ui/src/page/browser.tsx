/**
 * The scopes × keys browser the state page is built on.
 *
 * Layout adapts to the width the browser HAS (`useContainerNarrow` on its
 * own root, not a viewport media query — the console can host it in panes
 * of any size). Wide: three columns — scopes, the selected scope's keys,
 * and the value workspace side by side. Under NARROW_BELOW px it becomes a
 * drill-in flow: scopes → keys → value, one pane at a time with ← back
 * buttons.
 *
 * The worker owns list membership and order. Keep only the scope names
 * between visits. The value workspace guards its own draft.
 *
 * Create and delete (./entries): "New scope" in the scopes column and
 * "New key" in the keys column open one form (./NewEntryDialog); the keys
 * column deletes its scope and the value header deletes its key, each
 * behind the console's ConfirmDialog.
 */

import {
  Button,
  ConfirmDialog,
  EmptyState,
  type Host,
  IconButton,
  KeyCombo,
  List,
  ListItem,
  type PageCommandsApi,
  PageSidebar,
  type PanelContextEvent,
  Skeleton,
  StatusPanel,
  uiClasses,
  useConfirm,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useContainerNarrow, useWorkerLive } from '@iii-dev/console-ui/hooks'
import {
  ArrowLeft,
  Database,
  FolderClosed,
  FolderPlus,
  KeyRound,
  Plus,
  RefreshCw,
  Trash2,
} from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { useCallback, useEffect, useId, useRef, useState } from 'react'
import { ON_CHANGED_FN, useStateEventHub, useStateEvents } from '../lib/events'
import { deleteEntry, deleteScope } from './entries'
import { type NewEntryRequest, NewEntryDialog } from './NewEntryDialog'
import { parseStatePanelContext } from './panel-context'
import { ValueEditor } from './ValueEditor'

/** Container width (px) below which the browser collapses to the
 * drill-in scopes ⇄ keys ⇄ value flow. */
const NARROW_BELOW = 800

/** Transient per-row highlight for live-arrived changes. */
function useFlash(): [ReadonlySet<string>, (k: string) => void] {
  const [flashed, setFlashed] = useState<ReadonlySet<string>>(new Set())
  const mark = useCallback((k: string) => {
    setFlashed((prev) => new Set(prev).add(k))
  }, [])
  useEffect(() => {
    if (!flashed.size) return
    const timer = window.setTimeout(() => setFlashed(new Set()), 1400)
    return () => window.clearTimeout(timer)
  }, [flashed])
  return [flashed, mark]
}

/** Shared column body: error / loading / empty / row list. */
function ColumnBody({
  error,
  noun,
  onRetry,
  rows,
  selected,
  flashed,
  onOpen,
  empty,
}: {
  error: string | null
  noun: string
  onRetry: () => void
  rows: string[] | null
  selected: string | null
  flashed: ReadonlySet<string>
  onOpen: (row: string) => void
  empty: ReactNode
}) {
  return (
    <div className="state-ui-col-scroll">
      {error ? (
        <StatusPanel
          variant="alert"
          headline={`The ${noun} list could not be loaded.`}
          detail={error}
          action={
            <Button variant="ghost" size="sm" onClick={onRetry}>
              retry
            </Button>
          }
        />
      ) : null}
      {rows === null && error ? null : rows === null ? (
        <div className="state-ui-col-skel" aria-hidden>
          {[60, 80, 40, 70].map((w) => (
            <Skeleton key={w} className="state-ui-skel" style={{ width: `${w}%` }} />
          ))}
        </div>
      ) : rows.length === 0 ? (
        empty
      ) : (
        <List>
          {rows.map((row) => (
            <ListItem
              key={row}
              selected={row === selected}
              aria-current={row === selected ? 'true' : undefined}
              className={flashed.has(row) ? 'state-ui-flash' : undefined}
              onClick={() => onOpen(row)}
              leading={noun === 'scope' ? <FolderClosed size={16} aria-hidden /> : <KeyRound size={16} aria-hidden />}
              label={<span className="state-ui-name">{row}</span>}
            />
          ))}
        </List>
      )}
    </div>
  )
}

export function StateBrowser({
  host,
  panelSide = 'left',
  panelContext,
  commands,
}: {
  host: Host
  panelSide?: 'left' | 'right'
  panelContext?: PanelContextEvent
  commands?: PageCommandsApi
}) {
  const id = useId().replace(/[^a-z0-9]/gi, '')
  const { data: scopes, error: scopesError, refresh: loadScopes, fresh, loading } = useWorkerLive({
    iii: host.iii,
    handlerId: `iii::state-ui::scopes-${id}`,
    sources: [{
      function_id: ON_CHANGED_FN,
      filters: { 'input.event_type': { $in: ['state:created', 'state:deleted'] } },
    }],
    remember: ['state::list_groups'],
    fetch: async () => (await host.iii.call<{ groups: string[] }>('state::list_groups', {})).groups,
    onEvent: (groups, event) => {
      if (!event || typeof event !== 'object' || !('scope' in event) || !('event_type' in event)) return
      // A write in a known scope cannot change this list unless it deletes a key.
      if (event.event_type === 'state:created' && typeof event.scope === 'string' && groups.includes(event.scope)) return groups
    },
  })
  const [scopeFlash, flashScope] = useFlash()

  const [scope, setScope] = useState<string | null>(null)
  const [key, setKey] = useState<string | null>(null)

  const [keys, setKeys] = useState<string[] | null>(null)
  const [keysError, setKeysError] = useState<string | null>(null)
  const [keyFlash, flashKey] = useFlash()

  const { ref: rootRef, narrow } = useContainerNarrow({ below: NARROW_BELOW })

  const subscribe = useStateEventHub(host, scope)
  const previous = useRef(scopes)
  useEffect(() => {
    if (!fresh || !scopes) return
    if (previous.current) {
      const before = new Set(previous.current)
      for (const name of scopes) if (!before.has(name)) flashScope(name)
    }
    previous.current = scopes
  }, [fresh, scopes, flashScope])
  const scopeRef = useRef(scope)
  scopeRef.current = scope

  // The open editor reports unsaved edits up; navigating away asks first.
  const dirtyRef = useRef(false)
  const onDirtyChange = useCallback((dirty: boolean) => {
    dirtyRef.current = dirty
  }, [])
  const { confirm, dialog } = useConfirm()
  const confirmDiscard = async () =>
    !dirtyRef.current || confirm({ title: 'Discard unsaved changes?', confirmLabel: 'Discard', tone: 'danger' })

  const request = useRef(0)
  const [keysFresh, setKeysFresh] = useState(false)
  const [listedScope, setListedScope] = useState(scope)
  if (listedScope !== scope) {
    setListedScope(scope)
    setKeys(null)
    setKeysError(null)
    setKeysFresh(false)
  }
  const loadKeys = useCallback(() => {
    if (scope === null) return
    const current = ++request.current
    setKeysFresh(false)
    host.iii
      .call<{ keys: string[] }>('state::list_keys', { scope })
      .then((r) => {
        if (request.current !== current) return
        setKeysError(null)
        setKeys(r.keys)
        setKeysFresh(true)
      })
      .catch((err: unknown) => {
        if (request.current === current) setKeysError(errorMessage(err))
      })
  }, [host, scope])
  useEffect(() => {
    setKeysFresh(false)
    loadKeys()
    return () => {
      request.current++
    }
  }, [loadKeys])
  const writable = fresh && keysFresh && !keysError && !scopesError

  // A context from the palette source (or another worker's "inspect this
  // key" affordance) selects a scope, then its key, as each list loads —
  // the page can mount before the first fetch resolves.
  const appliedContextRef = useRef(0)
  useEffect(() => {
    if (!panelContext || panelContext.id === appliedContextRef.current) return
    const context = parseStatePanelContext(panelContext.context)
    if (!context) {
      appliedContextRef.current = panelContext.id
      return
    }
    if (!fresh || scopes === null) return
    if (!scopes.includes(context.scope)) {
      appliedContextRef.current = panelContext.id
      return
    }
    if (scope !== context.scope) {
      setScope(context.scope)
      setKey(null)
      return
    }
    if (!keysFresh || keys === null) return
    if (!keys.includes(context.key)) {
      appliedContextRef.current = panelContext.id
      return
    }
    appliedContextRef.current = panelContext.id
    setKey(context.key)
  }, [panelContext, scopes, scope, keys, fresh, keysFresh])

  useStateEvents(subscribe, (e) => {
    if (e.scope !== scope) return
    if (e.event_type !== 'state:deleted') flashKey(e.key)
    if (e.event_type !== 'state:updated' || !keys?.includes(e.key)) loadKeys()
  })

  const openScope = async (next: string) => {
    if (next === scope && !narrow) return
    if (!(await confirmDiscard())) return
    setScope(next)
    setKey(null)
  }
  const openKey = async (next: string) => {
    if (next === key) return
    if (!(await confirmDiscard())) return
    setKey(next)
  }
  const backToScopes = async () => {
    if (!(await confirmDiscard())) return
    setScope(null)
    setKey(null)
  }
  const backToKeys = async () => {
    if (!(await confirmDiscard())) return
    setKey(null)
  }

  // ── create / delete ────────────────────────────────────────────────
  const [newEntry, setNewEntry] = useState<NewEntryRequest | null>(null)
  const openNewEntry = async (request: NewEntryRequest) => {
    if (!(await confirmDiscard())) return
    setNewEntry(request)
  }
  const onCreated = (entry: { scope: string; key: string }) => {
    setNewEntry(null)
    loadScopes()
    if (entry.scope === scopeRef.current) loadKeys()
    else setScope(entry.scope)
    // The panel-context effect's pattern: a scope switch reloads keys, so
    // the key is selected directly — the editor loads it by name.
    setKey(entry.key)
  }

  const [pendingDelete, setPendingDelete] = useState<
    { kind: 'key'; scope: string; key: string } | { kind: 'scope'; scope: string } | null
  >(null)
  const confirmDelete = async () => {
    const target = pendingDelete
    if (!target || !writable) return
    if (target.kind === 'key') {
      await deleteEntry(host.iii, target.scope, target.key)
      if (scopeRef.current === target.scope) {
        loadKeys()
      }
      setKey((current) => (scopeRef.current === target.scope && current === target.key ? null : current))
    } else {
      await deleteScope(host.iii, target.scope)
      if (scopeRef.current === target.scope) {
        setScope(null)
        setKey(null)
      }
    }
    loadScopes()
  }

  // Narrow: one pane at a time — scopes, keys, or the opened value.
  const showScopes = !narrow || scope === null
  const showKeys = !narrow || (scope !== null && key === null)
  const showDoc = !narrow || key !== null

  return (
    <div
      className={`state-ui-browser${narrow ? ' narrow' : ''}${panelSide === 'right' ? ' right' : ''}`}
      ref={rootRef}
    >
      {dialog}
      <NewEntryDialog
        host={host}
        key={newEntry?.kind ?? 'closed'}
        request={newEntry}
        disabled={newEntry?.kind === 'key' && !writable}
        onOpenChange={(open) => {
          if (!open) setNewEntry(null)
        }}
        onCreated={onCreated}
      />
      <ConfirmDialog
        open={pendingDelete !== null && writable}
        onOpenChange={(open) => {
          if (!open) setPendingDelete(null)
        }}
        title={pendingDelete?.kind === 'scope' ? 'Delete this scope?' : 'Delete this key?'}
        description={
          pendingDelete?.kind === 'scope'
            ? 'Every key in the scope and its value are deleted. This cannot be undone.'
            : 'The key and its value are deleted from the scope. This cannot be undone.'
        }
        confirmLabel={pendingDelete?.kind === 'scope' ? 'Delete scope' : 'Delete key'}
        busyLabel="Deleting…"
        tone="danger"
        onConfirm={confirmDelete}
      />
      {showScopes ? (
        <PageSidebar
          label="scopes"
          side={panelSide}
          collapsible
          storageKey="state:scopes"
          defaultWidth={208}
          narrow={narrow}
          className="state-ui-col scopes"
          data-autofocus=""
          tabIndex={-1}
          header={
            <div className="state-ui-col-head state-ui-primary-head">
              <span className={uiClasses.eyebrow}>scopes</span>
              <span className="spacer" />
              {scopes && !fresh ? <span className="count">{loading ? 'Updating…' : 'Update failed'}</span> : null}
              {scopes !== null && !scopesError ? (
                <span className="count">{scopes.length}</span>
              ) : null}
              <IconButton
                label="New scope"
                onClick={() => void openNewEntry({ kind: 'scope', scope: '' })}
              >
                <FolderPlus size={16} aria-hidden />
              </IconButton>
              <IconButton label="refresh scopes" onClick={loadScopes}>
                <RefreshCw size={16} aria-hidden />
              </IconButton>
            </div>
          }
        >
          <ColumnBody
            error={scopesError}
            noun="scope"
            onRetry={loadScopes}
            rows={scopes}
            selected={scope}
            flashed={scopeFlash}
            onOpen={openScope}
            empty={
              <EmptyState
                compact
                title="No scopes yet."
                description="A scope appears here live with its first state::set."
              />
            }
          />
        </PageSidebar>
      ) : null}

      {showKeys ? (
        <aside className="state-ui-col keys" aria-label="key list">
          {scope === null ? (
            <>
              <header className="state-ui-col-head">
                <span className={uiClasses.eyebrow}>keys</span>
              </header>
              <div className="state-ui-col-hint">
                Select a scope to list its keys.
              </div>
            </>
          ) : (
            <>
              <header className="state-ui-col-head">
                {narrow ? (
                  <IconButton label="back to scopes" onClick={backToScopes}>
                    <ArrowLeft size={16} aria-hidden />
                  </IconButton>
                ) : null}
                <span className="scope-name" title={scope}>
                  {scope}
                </span>
                <span className="spacer" />
                {!writable && !keysError ? <span className="count">Updating…</span> : null}
                {keys !== null && !keysError ? (
                  <span className="count">{keys.length}</span>
                ) : null}
                <IconButton
                  label="New key"
                  disabled={!writable}
                  onClick={() => void openNewEntry({ kind: 'key', scope })}
                >
                  <Plus size={16} aria-hidden />
                </IconButton>
                <IconButton label={`refresh keys of ${scope}`} onClick={loadKeys}>
                  <RefreshCw size={16} aria-hidden />
                </IconButton>
                <IconButton
                  label="Delete scope"
                  disabled={!writable || !keys?.length}
                  onClick={() => setPendingDelete({ kind: 'scope', scope })}
                >
                  <Trash2 size={16} aria-hidden />
                </IconButton>
              </header>
              <ColumnBody
                error={keysError}
                noun="key"
                onRetry={loadKeys}
                rows={keys}
                selected={key}
                flashed={keyFlash}
                onOpen={openKey}
                empty={
                  <EmptyState
                    compact
                    title="Scope is empty."
                    description="New writes appear here live; the scope disappears once its last key is deleted."
                  />
                }
              />
            </>
          )}
        </aside>
      ) : null}

      {showDoc ? (
        <section className="state-ui-doc" aria-label="value workspace">
          {scope === null || key === null ? (
            <div className="state-ui-hero">
              <EmptyState
                icon={Database}
                title="Select a key"
                description="Pick a scope, then a key, to view and edit its JSON value. Edits save back with state::set; remote changes stream in live."
              />
              <p className="state-ui-hero-hint">
                <KeyCombo binding="Mod+S" /> saves
              </p>
            </div>
          ) : (
            <ValueEditor
              // Remount per entry so draft/save state never leaks across keys.
              key={`${scope}\u0000${key}`}
              host={host}
              scope={scope}
              itemKey={key}
              subscribe={subscribe}
              writable={writable}
              missing={keysFresh && !keysError && keys !== null && !keys.includes(key)}
              listError={scopesError ?? keysError}
              retryLists={() => {
                if (scopesError) loadScopes()
                if (keysError) loadKeys()
              }}
              narrow={narrow}
              onBack={backToKeys}
              onDirtyChange={onDirtyChange}
              onRequestDelete={keys?.includes(key) ? () => setPendingDelete({ kind: 'key', scope, key }) : undefined}
              commands={commands}
            />
          )}
        </section>
      ) : null}
    </div>
  )
}
