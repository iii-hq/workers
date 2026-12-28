/**
 * The database page (page `database`): the database worker's console surface —
 * configured databases, their schema, paged and sortable table contents with a
 * row inspector, an ad-hoc SQL panel, a schema diagram, connection health, and
 * the writes landing in the selected table as they commit.
 *
 * Chrome is the shared page shell (PageShell/PageHeader/PageBody/PageSidebar/
 * PageMain from @iii-dev/console-ui): identity and database-level controls in
 * the header, a segmented panel switcher under it, then the schema tree as the
 * navigation column beside the active panel. Layout adapts to the width the
 * page HAS (`useContainerNarrow` on its own root, not a viewport media query —
 * the console hosts pages in panes of any size): under NARROW_BELOW px it
 * becomes a drill-in flow — the tree fills the pane, opening a table (or
 * picking a panel) swaps to the workspace with a ← back button. Panels stay
 * MOUNTED through all of it, so drilling out never destroys a sql draft, the
 * data tab's filters, the changes feed, or a hand-arranged diagram.
 *
 * Nothing here computes what the worker can compute. The catalog, the filter
 * compiler, the plan parser and the diagram layout all live in `handlers/`,
 * which is why an agent can ask the same questions this page answers. The page
 * fetches and draws.
 *
 * The grid and its affordances stay read-only; the SQL panel runs writes,
 * routed through `database::execute` — the same function agents call, so
 * engine policy and `database::on-row-changed` observers treat both alike.
 *
 * The host only mounts this page when the database worker is connected, so
 * there is no presence gate here; a failed `listDatabases` surfaces as the
 * "worker unavailable" panel below.
 */

import {
  Button,
  EmptyState,
  type Host,
  IconButton,
  PageBody,
  PageHeader,
  PageMain,
  type PageRenderProps,
  PageShell,
  PageSidebar,
  ShadcnBadge,
  ShadcnSelect,
  ShadcnSelectContent,
  ShadcnSelectItem,
  ShadcnSelectTrigger,
  ShadcnSelectValue,
  ShadcnTabs,
  ShadcnTabsList,
  ShadcnTabsTrigger,
  Skeleton,
  StatusPanel,
  Toolbar,
  uiClasses,
  useConfirm,
} from '@iii-dev/console-ui'
import { useContainerNarrow, usePaneState } from '@iii-dev/console-ui/hooks'
import {
  Activity,
  ChevronLeft,
  ChevronRight,
  CircleAlert,
  Database,
  Eye,
  History,
  type LucideIcon,
  Network,
  RefreshCw,
  SquareTerminal,
  Table2,
} from '@iii-workers/icons'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { TEST_STAGE_LABELS } from '../configuration/connection'
import { ALL, type Capabilities, MIN_VERSION_HINT, probe } from '../lib/capabilities'
import { ConnectionIcon } from '../lib/connection-icons'
import { DB, dbEndpoint } from '../lib/rpc'
import { ChangesPanel } from './ChangesPanel'
import { commonSchema, type DbInfo, driverLabel, listDbs, listTables, PAGE_SIZE, quoteTableRef } from './db-data'
import { ErdPanel } from './ErdPanel'
import { HealthPanel } from './HealthPanel'
import { type PanelMode, parsePageView, parseTableLook, type TableLook } from './kept-view'
import { parseDatabasePanelContext } from './panel-context'
import { SchemaTree } from './SchemaTree'
import { SqlPanel, type SqlPanelHandle } from './SqlPanel'
import { TableDataPanel } from './TableDataPanel'
import { useDatabaseRead } from './useDatabaseRead'

/**
 * Modes whose function the worker may not have. A panel whose function is
 * missing is hidden rather than rendered as a control that always errors — an
 * older worker should look smaller, not broken.
 */
const MODE_REQUIRES: Partial<Record<PanelMode, string>> = {
  diagram: DB.schemaDiagram,
  health: DB.health,
}

const ALWAYS: PanelMode[] = ['data', 'sql']

const PANEL_LABELS: Record<PanelMode, string> = {
  data: 'Data',
  sql: 'SQL',
  diagram: 'Diagram',
  health: 'Health',
  changes: 'Changes',
}

const PANEL_ICONS: Record<PanelMode, LucideIcon> = {
  data: Table2,
  sql: SquareTerminal,
  diagram: Network,
  health: Activity,
  changes: History,
}

/** Container width (px) below which the page collapses to the drill-in
 * tree ⇄ panel flow. */
const NARROW_BELOW = 850

/** One step of following a foreign key. */
interface Hop {
  table: string
  column: string
  value: unknown
}

/** The newest open request each pane has answered. The console hands it in
 * again when the page comes back, and it must not win twice. */
const answered = new Map<string, number>()
/** The newest any pane has. One that comes back to its own place later, in
 * another workspace tab, is not who it was meant for. */
let newestAnswered = 0
function answer(paneKey: string, id: number) {
  answered.set(paneKey, id)
  newestAnswered = Math.max(newestAnswered, id)
}

export function DatabasePage({
  host,
  panelSide = 'left',
  tabId = '',
  paneId = '',
  onRequestClose,
  panelContext,
  commands,
}: { host: Host } & Partial<PageRenderProps>) {
  const paneKey = paneId || tabId
  const [kept, keep] = usePaneState<unknown>(`database:${paneKey}:view`, null)
  const [left] = useState(() => parsePageView(kept))
  const [meantForOthers] = useState(left.table === null ? 0 : newestAnswered)
  const [keptLook, keepLook] = usePaneState<unknown>(`database:${paneKey}:table`, null)
  const [selectedDb, setSelectedDb] = useState(left.db)
  const [selectedTable, setSelectedTable] = useState(left.table)
  const [mode, setMode] = useState(left.mode)
  const [seedSql, setSeedSql] = useState<string | undefined>(undefined)
  const [bump, setBump] = useState(0)
  const [caps, setCaps] = useState<Capabilities>(ALL)
  // Where following foreign keys has taken you. The last entry supplies the
  // filter the current table opens with.
  const [trail, setTrail] = useState<Hop[]>([])

  // The filters and the sort the page was left with, for the table it comes
  // back to. A table opened from here on starts afresh.
  const [firstLook] = useState(() =>
    left.db && left.table ? parseTableLook(keptLook, left.db, left.table) : undefined,
  )
  const lookUsed = useRef(false)
  const onLook = useCallback(
    (look: TableLook) => {
      lookUsed.current = true
      keepLook(look)
    },
    [keepLook],
  )

  const { ref: rootRef, narrow } = useContainerNarrow({ below: NARROW_BELOW })
  // Narrow drill-in: false shows the tree, true the active panel. Wide mode
  // shows both and ignores it.
  const [drilled, setDrilled] = useState(left.drilled)
  const { confirm, dialog } = useConfirm()

  // The SQL panel reports whether it holds a statement worth guarding — a
  // database switch remounts it, and an unsaved statement must not vanish
  // silently.
  const sqlDirtyRef = useRef(false)
  const onSqlDirtyChange = useCallback((dirty: boolean) => {
    sqlDirtyRef.current = dirty
  }, [])
  // Lets the `S` command move focus into the Monaco editor after switching
  // the panel to SQL — the panel itself owns the editor instance.
  const sqlPanelRef = useRef<SqlPanelHandle>(null)

  const follow = useCallback((table: string, column: string, value: unknown) => {
    setTrail((prev) => [...prev, { table, column, value }])
    setSelectedTable(table)
    setMode('data')
  }, [])

  /** Truncate the trail at `depth`, the way a breadcrumb behaves. */
  const goBackTo = useCallback((depth: number) => {
    setTrail((prev) => {
      const next = prev.slice(0, depth)
      const last = next[next.length - 1]
      setSelectedTable(last ? last.table : null)
      return next
    })
  }, [])

  const arrival = useMemo(() => {
    const last = trail[trail.length - 1]
    if (!last) return undefined
    return [{ column: last.column, op: 'equals' as const, value: last.value }]
  }, [trail])

  /**
   * Identity of the arrival filter, for the panel's remount key.
   *
   * `TableDataPanel` seeds its filters from `initialFilters` on mount only, so
   * arriving at the *same* table with a different value — a self-referencing
   * key, or a breadcrumb jump that truncates the trail — must remount it.
   * Keying on trail length alone missed both.
   */
  const arrivalKey = useMemo(() => {
    const last = trail[trail.length - 1]
    return last ? `${trail.length}:${last.column}=${String(last.value)}` : '0'
  }, [trail])

  // One probe per mount: which optional functions this worker actually has.
  useEffect(() => {
    let alive = true
    probe(host).then((c) => {
      if (alive) setCaps(c)
    })
    return () => {
      alive = false
    }
  }, [host])

  const modes = useMemo(() => {
    const optional = (['diagram', 'health', 'changes'] as const).filter((m) => {
      const needed = MODE_REQUIRES[m]
      return !needed || caps.has(needed as never)
    })
    return [...ALWAYS, ...optional] as PanelMode[]
  }, [caps])

  // Hidden-not-broken leaves a trace: an older worker's page looks smaller,
  // and this one line says why (MIN_VERSION_HINT exists for exactly this).
  const hiddenModes = useMemo(
    () => (['diagram', 'health', 'changes'] as const).filter((m) => !modes.includes(m)),
    [modes],
  )

  // Never leave the page on a mode that just disappeared.
  useEffect(() => {
    if (!modes.includes(mode)) setMode('data')
  }, [modes, mode])

  const dbsFetcher = useCallback(() => listDbs(host), [host])
  const dbsRead = useDatabaseRead(true, dbsFetcher)
  const dbs = dbsRead.data ?? []
  const activeDb: DbInfo | undefined = dbs.find((db) => db.name === selectedDb) ?? dbs[0]

  // The list travels with the name of the database it came from. The read
  // hook keeps its previous data while a switch's fetch is in flight or
  // failed — untagged, mysql's tables kept rendering under a postgres
  // header, down to a stale "14 tables in postgres" count beside the
  // postgres error.
  const tablesFetcher = useCallback(() => {
    if (!activeDb) return Promise.resolve(null)
    const db = activeDb.name
    return listTables(host, db, activeDb.driver).then((list) => ({ db, list }))
  }, [host, activeDb])
  const tablesRead = useDatabaseRead(!!activeDb, tablesFetcher)
  const tables = tablesRead.data && tablesRead.data.db === activeDb?.name ? tablesRead.data.list : []
  const tableCount = tables.filter((t) => t.kind === 'table').length
  // A schema every table shares (`public.`) is noise in a list of names.
  const schemaPrefix = commonSchema(tables.map((t) => t.name))
  const viewCount = tables.length - tableCount

  // Selection means "open these rows" on data, a focus on the diagram, a
  // table to observe on changes — sql and health barely use it, and the rail says so
  // rather than letting the highlight imply navigation everywhere.
  const passiveAside = mode === 'sql' || mode === 'health'

  // Keep the selected table valid when the db or its table list changes. A
  // list that is still on its way says nothing about it.
  const tablesKnown = !!activeDb && tablesRead.data?.db === activeDb.name
  useEffect(() => {
    if (selectedTable && tablesKnown && !tables.some((t) => t.name === selectedTable)) {
      setSelectedTable(null)
    }
  }, [tables, tablesKnown, selectedTable])
  // A database that is gone leaves the page on the first one, without the table.
  useEffect(() => {
    if (!activeDb || !selectedDb || activeDb.name === selectedDb) return
    setSelectedDb(undefined)
    setSelectedTable(null)
  }, [activeDb, selectedDb])

  // The first database is only where the page starts. With a table open it is
  // the chosen one: another may come first tomorrow, with a table of that name.
  useEffect(() => {
    if (activeDb && selectedTable && !selectedDb) setSelectedDb(activeDb.name)
  }, [activeDb, selectedTable, selectedDb])

  useEffect(
    () => keep({ db: selectedDb, table: selectedTable, mode, drilled }),
    [keep, selectedDb, selectedTable, mode, drilled],
  )

  /**
   * A statement the SQL panel can offer that runs here. Prefers the selected
   * table, falls back to the first one — the point is that it is real, not
   * that it is interesting.
   */
  const starterSql = useMemo(() => {
    if (!activeDb) return undefined
    const target = tables.find((t) => t.name === selectedTable) ?? tables[0]
    if (!target) return undefined
    return `select * from ${quoteTableRef(activeDb.driver, target.name)} limit ${PAGE_SIZE}`
  }, [activeDb, tables, selectedTable])

  const refresh = () => {
    dbsRead.refresh()
    tablesRead.refresh()
    setBump((b) => b + 1)
  }

  const pickMode = (m: PanelMode) => {
    setMode(m)
    // Picking a panel is an intent to look at it — in the drill-in flow that
    // means leaving the tree.
    if (narrow) setDrilled(true)
  }

  // A context from the palette source (or another worker's "inspect this
  // table" affordance) selects a table once its database's list has loaded.
  // Left unapplied rather than clearing selectedTable while it loads — the
  // db/table pair only becomes valid once both requests settle.
  const shellRef = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!panelContext || panelContext.id === answered.get(paneKey) || panelContext.id <= meantForOthers) return
    const context = parseDatabasePanelContext(panelContext.context)
    if (!context) {
      answer(paneKey, panelContext.id)
      return
    }
    const targetDb = context.db ?? activeDb?.name
    if (!targetDb) return
    if (targetDb !== activeDb?.name) {
      if (dbs.some((d) => d.name === targetDb)) {
        setSelectedDb(targetDb)
        setSelectedTable(null)
      }
      return
    }
    // A connection without a table (a mention, say): showing it is all.
    if (!context.table) {
      answer(paneKey, panelContext.id)
      return
    }
    const table = context.table
    if (!tables.some((t) => t.name === table)) return
    answer(paneKey, panelContext.id)
    setTrail([])
    setSelectedTable(table)
    setMode('data')
    if (narrow) setDrilled(true)
  }, [panelContext, paneKey, meantForOthers, activeDb, dbs, tables, narrow])

  // The page's verbs, for the palette and for the keyboard while this pane
  // has the focus. The keys stay clear of the console's own.
  useEffect(
    () =>
      commands?.register([
        {
          id: 'focus-sql',
          title: 'Focus the SQL editor',
          detail: 'Switch to the SQL panel and start typing a statement',
          keywords: ['sql', 'query', 'editor'],
          enabled: () => !!activeDb,
          run: () => {
            pickMode('sql')
            window.requestAnimationFrame(() => sqlPanelRef.current?.focus())
          },
        },
        {
          id: 'refresh',
          title: 'Refresh',
          detail: 'Reload databases, tables and the active panel',
          keywords: ['reload'],
          run: refresh,
        },
        {
          id: 'focus-tables',
          title: 'Focus the table filter',
          detail: 'Jump to the table list and start typing to filter it',
          keywords: ['tables', 'filter', 'schema'],
          enabled: () => !!activeDb,
          run: () => {
            if (narrow) setDrilled(false)
            window.requestAnimationFrame(() =>
              shellRef.current?.querySelector<HTMLElement>('[data-db-tables-filter]')?.focus(),
            )
          },
        },
      ]),
    [commands, activeDb, narrow],
  )

  // A configured database without a `url` (redacted in the worker's config
  // response) still counts as configured — fall back to its name, not to the
  // "nothing here" copy. Structured entries describe themselves as
  // host:port/db (or the file).
  const subtitle = activeDb ? dbEndpoint(activeDb) : dbsRead.error ? 'Worker not connected' : 'No database configured'

  // Narrow: one pane at a time. Wide: both, with an optionally collapsed rail.
  const showSide = !narrow || !drilled
  const showMain = !narrow || drilled

  return (
    <PageShell ref={shellRef} className="db-ui-shell">
      {dialog}
      <PageHeader
        className="db-ui-header"
        icon={activeDb ? <ConnectionIcon name={activeDb.icon} color={activeDb.color} /> : <Database size={16} />}
        title="Database"
        description={subtitle}
        actions={
          <>
            {activeDb ? (
              <ShadcnBadge variant="outline" className="db-ui-driver">
                {driverLabel(activeDb.driver)}
              </ShadcnBadge>
            ) : null}
            {activeDb && dbs.length > 1 ? (
              <ShadcnSelect
                items={dbs.map((db) => ({ value: db.name, label: db.name }))}
                value={activeDb.name}
                onValueChange={async (next) => {
                  if (!next || next === activeDb.name) return
                  // The SQL panel is per-database (remounted on switch), so an
                  // unsaved statement would vanish — ask first.
                  if (
                    sqlDirtyRef.current &&
                    !(await confirm({
                      title: 'Discard the unsaved SQL statement?',
                      confirmLabel: 'Discard',
                      tone: 'danger',
                    }))
                  )
                    return
                  setSelectedDb(next)
                  setSelectedTable(null)
                }}
              >
                <ShadcnSelectTrigger size="sm" className="db-ui-dbpick" aria-label="database">
                  <Database size={16} aria-hidden />
                  <ShadcnSelectValue />
                </ShadcnSelectTrigger>
                <ShadcnSelectContent align="end" alignItemWithTrigger={false}>
                  {dbs.map((db) => (
                    // The connection's state where it is chosen: one that the
                    // worker could not open says why before it is picked.
                    <ShadcnSelectItem key={db.name} value={db.name} label={db.name} title={db.url}>
                      <span className="db-ui-dbpick-row">
                        <span className="name">{db.name}</span>
                        <span className="meta">
                          {db.error ? `Unavailable · ${db.error}` : `${driverLabel(db.driver)} · ${dbEndpoint(db)}`}
                        </span>
                      </span>
                    </ShadcnSelectItem>
                  ))}
                </ShadcnSelectContent>
              </ShadcnSelect>
            ) : null}
            <IconButton label="Refresh database" onClick={refresh}>
              <RefreshCw size={16} aria-hidden />
            </IconButton>
          </>
        }
        onClose={onRequestClose}
      />

      {dbsRead.error ? (
        <div className="db-pad">
          <StatusPanel
            variant="alert"
            icon={<CircleAlert size={18} />}
            headline="Database worker unavailable"
            detail={dbsRead.error}
          />
        </div>
      ) : dbsRead.loading && dbs.length === 0 ? (
        <div className="db-pad">
          <div className={`db-msg ${uiClasses.pulse}`}>Loading databases…</div>
        </div>
      ) : dbs.length === 0 ? (
        <div className="db-pad">
          <EmptyState
            icon={Database}
            title="No databases configured"
            description="Databases are defined in the worker's configuration (databases: { name: { url } }) and appear here as soon as one connects."
          />
        </div>
      ) : (
        <div className={`db-ui-browser${narrow ? ' narrow' : ''}`} ref={rootRef}>
          {activeDb?.error ? (
            // The pool could not be built (an unresolvable secret, an
            // unreachable host): every read below would fail with less
            // context than the worker's own reason.
            <div className="db-pad db-ui-conn-error">
              <StatusPanel
                variant="alert"
                icon={<CircleAlert size={18} />}
                headline={
                  activeDb.errorStage
                    ? `${activeDb.name} is unavailable · ${TEST_STAGE_LABELS[activeDb.errorStage] ?? activeDb.errorStage}`
                    : `${activeDb.name} is unavailable`
                }
                detail={activeDb.error}
              />
            </div>
          ) : null}
          <div className="db-ui-modesbar">
            <ShadcnTabs value={mode} onValueChange={(next) => pickMode(next as PanelMode)} className="db-ui-tabs">
              <ShadcnTabsList variant="line" aria-label="Database panel" className="db-ui-tabs-list">
                {modes.map((panelMode) => {
                  const Icon = PANEL_ICONS[panelMode]
                  return (
                    <ShadcnTabsTrigger key={panelMode} value={panelMode} className="db-ui-tab">
                      <Icon size={16} aria-hidden />
                      {PANEL_LABELS[panelMode]}
                    </ShadcnTabsTrigger>
                  )
                })}
              </ShadcnTabsList>
            </ShadcnTabs>
            {hiddenModes.length > 0 ? (
              <span className="db-ui-modes-hint">
                {hiddenModes.map((item) => PANEL_LABELS[item]).join(' · ')} hidden: {MIN_VERSION_HINT}
              </span>
            ) : null}
          </div>

          <PageBody side={panelSide}>
            {/* Both panes stay in the tree and hide with [hidden] — narrow
                drill-in must not unmount the workspace (sql drafts, filters,
                the diagram's hand-arranged nodes all live there). */}
            <PageSidebar
              label="table list"
              side={panelSide}
              collapsible
              storageKey={`database:${tabId || 'page'}:schema`}
              defaultWidth={240}
              narrow={narrow}
              className={`db-ui-side${passiveAside ? ' passive' : ''}`}
              hidden={!showSide}
              header={
                <div className="db-ui-side-head">
                  <span className="label">Tables</span>
                  {tableCount > 0 ? (
                    <ShadcnBadge variant="secondary" className="count">
                      {tableCount}
                    </ShadcnBadge>
                  ) : null}
                  <span className="spacer" />
                </div>
              }
            >
              {passiveAside ? (
                <p className="db-ui-side-note">
                  {mode === 'health' ? 'Selection is not used on Health.' : 'Selection only seeds the SQL starter.'}
                </p>
              ) : null}
              <div className="db-ui-side-scroll">
                {tablesRead.error ? (
                  <p className="db-tree-msg alert" style={{ padding: '8px 12px' }}>
                    {tablesRead.error}
                  </p>
                ) : tablesRead.loading && tables.length === 0 ? (
                  <div className="db-skel">
                    <Skeleton style={{ display: 'block', height: 20, width: '100%' }} />
                    <Skeleton style={{ display: 'block', height: 20, width: '75%' }} />
                    <Skeleton style={{ display: 'block', height: 20, width: '83%' }} />
                  </div>
                ) : tables.length === 0 ? (
                  <p className="db-msg">No tables</p>
                ) : activeDb ? (
                  // Remount on db/refresh so lazily-cached columns re-read.
                  <SchemaTree
                    key={`${activeDb.name}:${bump}`}
                    host={host}
                    db={activeDb.name}
                    driver={activeDb.driver}
                    tables={tables}
                    selectedTable={selectedTable}
                    onSelectTable={(t) => {
                      // Choosing from the tree is a fresh start, not another hop.
                      setTrail([])
                      setSelectedTable(t)
                      if (narrow) {
                        // Opening a table shows its rows; sql/health don't
                        // render the selection, so drilling into them
                        // would look like nothing happened.
                        if (mode === 'sql' || mode === 'health') setMode('data')
                        setDrilled(true)
                      }
                    }}
                  />
                ) : null}
              </div>
            </PageSidebar>

            <PageMain className="db-ui-main" hidden={!showMain} aria-label="database workspace">
              {narrow ? (
                <Toolbar aria-label="drill-in" className="db-ui-backbar">
                  <IconButton label="back to the table list" onClick={() => setDrilled(false)}>
                    <ChevronLeft size={16} aria-hidden />
                  </IconButton>
                  <span className="title">{mode === 'data' && selectedTable ? selectedTable : PANEL_LABELS[mode]}</span>
                </Toolbar>
              ) : null}
              {trail.length > 0 && mode === 'data' ? (
                <nav className={`${uiClasses.toolbar} db-bar`} aria-label="foreign key trail">
                  <Button variant="ghost" size="sm" onClick={() => goBackTo(0)}>
                    {trail[0].table === selectedTable ? 'All tables' : 'Start'}
                  </Button>
                  {trail.map((hop, i) => (
                    <span key={`${hop.table}-${i}`} className="db-trail-seg">
                      <ChevronRight size={16} aria-hidden />
                      <Button
                        variant="ghost"
                        size="sm"
                        aria-current={i === trail.length - 1 ? 'step' : undefined}
                        onClick={() => goBackTo(i + 1)}
                      >
                        {hop.table}.{hop.column} = {String(hop.value)}
                      </Button>
                    </span>
                  ))}
                </nav>
              ) : null}
              {activeDb ? (
                <>
                  {/* Every panel that accumulates user work stays mounted and
                      hides (`.db-keep`) instead of unmounting: a peek at another
                      tab must not destroy a sql draft, the data tab's filters,
                      the changes feed, or a hand-arranged diagram. Health alone
                      remounts — it is a fresh-read tab, and kept mounted its
                      auto-refresh would keep polling while hidden. */}
                  <div className="db-keep" hidden={mode !== 'sql'}>
                    {/* Keyed by db only: a refresh reloads metadata without
                        wiping the draft. After a write commits, the page
                        refreshes so the table list, completions and starter SQL
                        can't disconfirm what just happened. */}
                    <SqlPanel
                      key={activeDb.name}
                      ref={sqlPanelRef}
                      host={host}
                      db={activeDb.name}
                      driver={activeDb.driver}
                      canFormat={caps.has(DB.formatSql)}
                      // `max_rows` shipped with formatSql: a worker that has
                      // one honours the other.
                      canLimit={caps.has(DB.formatSql)}
                      seedSql={seedSql}
                      tables={tables.map((t) => t.name)}
                      starterSql={starterSql}
                      onWrite={refresh}
                      onDirtyChange={onSqlDirtyChange}
                      onOpenTable={(table) => {
                        setTrail([])
                        setSelectedTable(table)
                        setMode('data')
                      }}
                    />
                  </div>
                  <div className="db-keep" hidden={mode !== 'data'}>
                    {!selectedTable ? (
                      tables.length > 0 ? (
                        // Nothing selected: the tables themselves, one click
                        // from open — not a card telling you to look left.
                        <div className="db-tablepick">
                          <div className="db-tablepick-head">
                            <p className="title">Choose a table</p>
                            <p className="hint">
                              {tableCount} table{tableCount === 1 ? '' : 's'}
                              {viewCount > 0 ? ` and ${viewCount} view${viewCount === 1 ? '' : 's'}` : ''} in{' '}
                              {activeDb.name}
                            </p>
                          </div>
                          <ul className="db-tablepick-list">
                            {tables.map((t) => {
                              const shown =
                                schemaPrefix && t.name.startsWith(`${schemaPrefix}.`)
                                  ? t.name.slice(schemaPrefix.length + 1)
                                  : t.name
                              const Icon = t.kind === 'view' ? Eye : Table2
                              return (
                                <li key={t.name}>
                                  <button
                                    type="button"
                                    className="db-tablepick-row"
                                    title={t.name}
                                    onClick={() => {
                                      setTrail([])
                                      setSelectedTable(t.name)
                                    }}
                                  >
                                    <Icon size={16} aria-hidden />
                                    <span className="name">{shown}</span>
                                    {t.kind === 'view' ? <span className="kind">view</span> : null}
                                  </button>
                                </li>
                              )
                            })}
                          </ul>
                        </div>
                      ) : (
                        <div className="db-pad db-data-empty">
                          <EmptyState
                            icon={Table2}
                            title="No tables yet"
                            description={`${activeDb.name} has no tables. Create one from the SQL tab and it shows up here.`}
                          />
                        </div>
                      )
                    ) : (
                      // Keyed by db/table/arrival — navigation restarts the
                      // panel clean. A header refresh re-reads through
                      // `refreshToken` instead of a key bump, so it can no
                      // longer wipe half-built filters.
                      <TableDataPanel
                        key={`${activeDb.name}:${selectedTable}:${arrivalKey}`}
                        host={host}
                        db={activeDb.name}
                        driver={activeDb.driver}
                        table={selectedTable}
                        kind={tables.find((t) => t.name === selectedTable)?.kind}
                        canInsert={caps.has(DB.insertRow)}
                        canSuggest={caps.has(DB.distinctValues)}
                        // Raw filters shipped with distinctValues; an older
                        // worker would ignore `raw` and fail on the empty column.
                        canRawFilter={caps.has(DB.distinctValues)}
                        initialFilters={arrival}
                        left={
                          !lookUsed.current && firstLook?.db === activeDb.name && firstLook.table === selectedTable
                            ? firstLook
                            : undefined
                        }
                        onLook={onLook}
                        onFollow={follow}
                        enabled
                        refreshToken={bump}
                        onOpenInSql={(table) => {
                          setSeedSql(`select * from ${quoteTableRef(activeDb.driver, table)} limit ${PAGE_SIZE}`)
                          setMode('sql')
                        }}
                      />
                    )}
                  </div>
                  {modes.includes('diagram') ? (
                    <div className="db-keep" hidden={mode !== 'diagram'}>
                      <ErdPanel
                        // Keyed by the selected table so switching in the tree
                        // opens the diagram around it. A mode switch no longer
                        // remounts, so zoom and dragged nodes survive a peek at
                        // the rows.
                        key={`${activeDb.name}:${bump}:${selectedTable ?? ''}`}
                        host={host}
                        db={activeDb.name}
                        focusTable={selectedTable}
                      />
                    </div>
                  ) : null}
                  {modes.includes('changes') ? (
                    <div className="db-keep" hidden={mode !== 'changes'}>
                      {/* Keyed by table: the feed is one observer per table. Kept mounted,
                          it keeps listening while you look at the rows it is
                          telling you about. */}
                      <ChangesPanel
                        key={`${activeDb.name}:${selectedTable ?? ''}`}
                        host={host}
                        db={activeDb.name}
                        table={selectedTable}
                        kind={tables.find((t) => t.name === selectedTable)?.kind}
                        onRefresh={refresh}
                      />
                    </div>
                  ) : null}
                  {/* Health also unmounts when the drill-in flow hides the
                      workspace — its auto-refresh must not poll a pane the
                      user drilled out of. */}
                  {mode === 'health' && showMain ? (
                    <HealthPanel key={activeDb.name} host={host} db={activeDb.name} refreshToken={bump} />
                  ) : null}
                </>
              ) : null}
            </PageMain>
          </PageBody>
        </div>
      )}
    </PageShell>
  )
}
