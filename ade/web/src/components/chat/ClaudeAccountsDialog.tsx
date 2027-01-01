import {
  ChevronRight,
  CircleArrowUp,
  Download,
  Plus,
  RefreshCw,
  Users,
} from '@iii-workers/icons'
import {
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import { ProjectDialog } from '@/components/projects/ProjectDialog'
import { ProjectDot } from '@/components/projects/ProjectDot'
import { Button } from '@/components/shadcn/button'
import { Dialog, DialogTitle } from '@/components/shadcn/dialog'
import {
  TabsList as SegmentedList,
  TabsTrigger as SegmentedTrigger,
} from '@/components/shadcn/tabs'
import { PanelDialogContent } from '@/components/ui/FormDialog'
import { IconButton } from '@/components/ui/IconButton'
import { PhoneHeader } from '@/components/ui/PhoneHeader'
import { Pressable } from '@/components/ui/Pressable'
import {
  Table,
  TableBody,
  TableCell,
  TableFrame,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/Table'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/Tabs'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { getDefaultBackend } from '@/lib/backend'
import {
  type ClaudeAccounts,
  type ClaudeAccountsGate,
  refreshClaudeAccounts,
  TMUX_WORKER,
  useClaudeAccounts,
} from '@/lib/backend/claude-accounts'
import {
  type ChatProject,
  parseProjectAccount,
  tildePath,
} from '@/lib/backend/projects'
import { refreshChatCapabilities } from '@/lib/chat-capabilities'
import {
  ADD_ACCOUNT,
  ALWAYS_GLOBAL,
  ANY_OTHER_FOLDER,
  COLUMN_ACCOUNT,
  COLUMN_FOLDERS,
  COLUMN_LOW,
  COLUMN_PROJECT,
  COLUMN_SESSIONS,
  foldersCell,
  INSTALL_TMUX,
  INTRO_PHONE,
  INTRO_WIDE,
  NEEDS_NEWER_TMUX,
  NEEDS_TMUX,
  NO_PROJECT_ROW,
  OPEN_IN_SETTINGS,
  oldestReading,
  PROJECTS_HEADING,
  PROJECTS_HINT,
  projectAccountCell,
  readAgo,
  SCREEN_TITLE,
  STAYS_PINNED,
  SWITCHES_WITH_GLOBAL,
  sessionsCell,
  TAB_ACCOUNTS_PHONE,
  TAB_ACCOUNTS_WIDE,
  TAB_PROJECTS,
  UPDATE_TMUX,
  usageError,
} from '@/lib/claude-accounts-words'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { addWorkersWithProgress } from '@/lib/onboarding/api'
import {
  sessionListHasMore,
  subscribeSessionListHasMore,
} from '@/lib/sessions/api'
import { cn } from '@/lib/utils'
import type { Conversation } from '@/types/chat'
import { AccountDot } from './AccountCard'
import {
  type AccountActions,
  AccountCards,
  AccountsStatus,
  useAccountActions,
  useUsageNow,
} from './AccountCards'
import {
  type ClaudeAccountsTab,
  onClaudeAccountsDialogRequest,
  requestClaudeAccountsDialog,
} from './claude-accounts-dialog-request'

/**
 * §4.3.6 short of the whole feature: "Update tmux" (a tmux without
 * `tmux::accounts::credential`) or "Install tmux" (no tmux); nothing for the
 * full feature or an engine without `harness::retry`.
 */
export function ClaudeAccountsGateNotice({
  gate,
}: {
  gate: ClaudeAccountsGate
}) {
  const [busy, setBusy] = useState(false)
  const [note, setNote] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  if (gate !== 'update' && gate !== 'install') return null
  const install = async () => {
    setBusy(true)
    setError(null)
    try {
      await addWorkersWithProgress([TMUX_WORKER], ({ note: line }) =>
        setNote(line ?? null),
      )
      setNote(null)
      void refreshChatCapabilities()
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
      setNote(null)
    } finally {
      setBusy(false)
    }
  }
  return (
    <div
      data-claude-accounts-gate={gate}
      className="flex flex-col gap-2 rounded-lg bg-muted px-3 py-2.5"
    >
      <div className="flex flex-wrap items-center gap-3">
        <p className="min-w-0 flex-1 text-sm text-ink">
          {gate === 'update' ? NEEDS_NEWER_TMUX : NEEDS_TMUX}
        </p>
        {gate === 'update' ? (
          <Button
            size="sm"
            variant="secondary"
            onClick={() => {
              // The workers page, where tmux updates; the capabilities are
              // read again once it is back.
              window.location.hash = '#/workers'
            }}
          >
            <CircleArrowUp aria-hidden />
            {UPDATE_TMUX}
          </Button>
        ) : (
          <Button
            size="sm"
            variant="secondary"
            disabled={busy}
            onClick={() => void install()}
          >
            <Download aria-hidden />
            {INSTALL_TMUX}
          </Button>
        )}
      </div>
      {note ? (
        <p role="status" className="text-xs text-ink-faint">
          {note}
        </p>
      ) : null}
      {error ? (
        <p role="alert" className="text-xs text-alert">
          {error}
        </p>
      ) : null}
    </div>
  )
}

interface ProjectRow {
  key: string
  project: ChatProject | null
  name: string
  folders: string
  account: string
  accountColor: string | null
  sessions: string
  low: string
}

function projectRows(
  data: ClaudeAccounts,
  projects: readonly ChatProject[],
  conversations: readonly Conversation[],
  /** The session list stopped at its page: every count is "N+". */
  more: boolean,
): ProjectRow[] {
  const claude = data.claude
  const global = claude?.global ?? null
  const globalName = global ? data.nameOf(global) : null
  const globalColor = data.account(global)?.color ?? null
  const roots = conversations.filter((c) => !c.draft && !c.parentId)
  const sessions = (list: Conversation[]) =>
    sessionsCell(
      list.length,
      list.filter((c) => c.status === 'working').length,
      more,
    )
  const rows: ProjectRow[] = projects.map((project) => {
    const choice = parseProjectAccount(project.account)
    const pinned = choice.mode === 'pinned' ? choice.account_id : null
    return {
      key: project.id,
      project,
      name: project.name,
      folders: foldersCell(project.folders, tildePath),
      account: projectAccountCell(choice, globalName, data.nameOf),
      accountColor: pinned
        ? (data.account(pinned)?.color ?? 'gray')
        : globalColor,
      sessions: sessions(roots.filter((c) => c.projectId === project.id)),
      low: pinned ? STAYS_PINNED : SWITCHES_WITH_GLOBAL,
    }
  })
  const known = new Set(projects.map((p) => p.id))
  rows.push({
    key: 'none',
    project: null,
    name: NO_PROJECT_ROW,
    folders: ANY_OTHER_FOLDER,
    account: ALWAYS_GLOBAL,
    accountColor: globalColor,
    sessions: sessions(
      roots.filter((c) => !c.projectId || !known.has(c.projectId)),
    ),
    low: SWITCHES_WITH_GLOBAL,
  })
  return rows
}

/** "Accounts by project" (§4.3.1): a table, a list of rows on a phone. */
/** The phone's row has no column heading to say what the number counts. */
function sessionsWord(count: string): string {
  return count === '1' ? '1 session' : `${count} sessions`
}

function ProjectsTab({
  data,
  narrow,
  onOpenProject,
}: {
  data: ClaudeAccounts
  narrow: boolean
  onOpenProject: (project: ChatProject) => void
}) {
  const realBackend = getDefaultBackend().id === 'real'
  const chatProjects = useChatProjects(realBackend)
  const ctx = useConversationsCtxOptional()
  // The counts come from the sidebar's list, which may stop short of the
  // oldest chats.
  const more = useSyncExternalStore(
    subscribeSessionListHasMore,
    sessionListHasMore,
    sessionListHasMore,
  )
  const rows = useMemo(
    () =>
      projectRows(data, chatProjects.projects, ctx?.conversations ?? [], more),
    [data, chatProjects.projects, ctx?.conversations, more],
  )
  return (
    <section className="flex flex-col gap-3" aria-label={PROJECTS_HEADING}>
      <div className="flex flex-col gap-1">
        <h3 className="text-base leading-5.5 font-semibold text-ink">
          {PROJECTS_HEADING}
        </h3>
        <p className="text-body text-ink-faint">{PROJECTS_HINT}</p>
      </div>
      {narrow ? (
        <ul className="flex flex-col divide-y divide-edge border-y border-edge">
          {rows.map((row) => (
            <li key={row.key}>
              <Pressable
                data-project-account-row={row.key}
                disabled={!row.project}
                onClick={() => row.project && onOpenProject(row.project)}
                className="flex min-h-14 w-full items-center gap-3 py-3 text-left text-body text-ink-faint enabled:hover:bg-surface-hover disabled:opacity-100"
              >
                <span className="flex min-w-0 flex-1 flex-col gap-1">
                  <span className="flex items-baseline gap-2 text-base leading-5.5 font-medium text-ink">
                    {row.project ? (
                      <ProjectDot
                        color={row.project.color}
                        className="self-center"
                      />
                    ) : null}
                    <span className="min-w-0 flex-1 truncate">{row.name}</span>
                    <span className="text-body font-normal text-ink-faint tabular-nums">
                      {sessionsWord(row.sessions)}
                    </span>
                  </span>
                  <span className="flex min-w-0 items-center gap-2 text-sm text-ink">
                    {row.accountColor ? (
                      <AccountDot color={row.accountColor} />
                    ) : null}
                    <span className="truncate">{row.account}</span>
                  </span>
                  <span>{row.low}</span>
                  <span className="truncate font-mono text-xs">
                    {row.folders}
                  </span>
                </span>
                {row.project ? (
                  <ChevronRight
                    aria-hidden
                    className="size-5 shrink-0 text-ink-faint"
                  />
                ) : null}
              </Pressable>
            </li>
          ))}
        </ul>
      ) : (
        <TableFrame>
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>{COLUMN_PROJECT}</TableHead>
                <TableHead>{COLUMN_FOLDERS}</TableHead>
                <TableHead>{COLUMN_ACCOUNT}</TableHead>
                <TableHead>{COLUMN_SESSIONS}</TableHead>
                <TableHead>{COLUMN_LOW}</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {rows.map((row) => (
                <TableRow
                  key={row.key}
                  data-project-account-row={row.key}
                  interactive={Boolean(row.project)}
                  aria-label={
                    row.project ? `Edit ${row.name}'s account` : undefined
                  }
                  onClick={
                    row.project
                      ? () => row.project && onOpenProject(row.project)
                      : undefined
                  }
                >
                  <TableCell>
                    <span className="flex items-center gap-2 font-medium text-ink">
                      {row.project ? (
                        <ProjectDot color={row.project.color} />
                      ) : null}
                      {row.name}
                    </span>
                  </TableCell>
                  <TableCell>
                    <span className="block max-w-56 truncate font-mono text-xs text-ink-faint">
                      {row.folders}
                    </span>
                  </TableCell>
                  <TableCell>
                    <span className="flex items-center gap-1.5 text-ink">
                      {row.accountColor ? (
                        <AccountDot color={row.accountColor} />
                      ) : null}
                      {row.account}
                    </span>
                  </TableCell>
                  <TableCell>
                    <span className="text-ink-faint tabular-nums">
                      {row.sessions}
                    </span>
                  </TableCell>
                  <TableCell>
                    <span className="text-ink-faint">{row.low}</span>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </TableFrame>
      )}
    </section>
  )
}

/** "Accounts and usage": the intro, what a switch is doing, the cards. */
function AccountsTab({
  data,
  actions,
  now,
  narrow,
}: {
  data: ClaudeAccounts
  actions: AccountActions
  now: number
  narrow: boolean
}) {
  return (
    <div className="flex flex-col gap-4">
      <p className="text-body text-ink-faint">
        {narrow ? INTRO_PHONE : INTRO_WIDE}
      </p>
      {data.error && !data.claude ? (
        <p role="alert" className="text-sm text-alert">
          {usageError(null)}: {data.error}
        </p>
      ) : null}
      <AccountsStatus data={data} actions={actions} />
      <AccountCards
        data={data}
        actions={actions}
        splits
        layout={narrow ? 'stack' : 'grid'}
        time={{ now }}
      />
    </div>
  )
}

/**
 * The open screen. On a phone it is the whole screen, with the app's bar at
 * the top and "Add account" at its foot; with a pointer both sit in the
 * dialog's header.
 */
function AccountsScreen({
  data,
  tab,
  onTab,
  narrow,
  onClose,
  onOpenProject,
}: {
  data: ClaudeAccounts
  tab: ClaudeAccountsTab
  onTab: (tab: ClaudeAccountsTab) => void
  narrow: boolean
  onClose: () => void
  onOpenProject: (project: ChatProject) => void
}) {
  const actions = useAccountActions(data)
  const now = useUsageNow()
  const full = data.gate === 'full'
  const readAt =
    oldestReading(data.claude?.accounts ?? []) ??
    data.usage?.generatedAtMs ??
    null
  const read =
    full && readAt ? (
      <span data-accounts-read="">{readAgo(readAt, now)}</span>
    ) : null
  const refresh = full ? (
    <IconButton
      label="Read the usage again"
      size={narrow ? 'touch' : 'md'}
      disabled={data.refreshing}
      onClick={() => void refreshClaudeAccounts(true)}
    >
      <RefreshCw
        aria-hidden
        className={cn(
          narrow ? 'size-5' : 'size-4',
          data.refreshing && 'animate-spin motion-reduce:animate-none',
        )}
      />
    </IconButton>
  ) : null
  const add = (
    <Button size={narrow ? 'touch' : 'lg'} onClick={actions.openAdd}>
      <Plus aria-hidden />
      {ADD_ACCOUNT}
    </Button>
  )
  return (
    <div className="flex min-h-0 flex-1 flex-col bg-background">
      {narrow ? (
        <PhoneHeader
          onBack={onClose}
          backLabel="Close"
          title={
            <DialogTitle>
              <span className="leading-5 font-semibold">{SCREEN_TITLE}</span>
            </DialogTitle>
          }
          subtitle={read}
          actions={refresh}
        />
      ) : (
        <div className="flex min-h-16 shrink-0 items-center gap-2 pt-3 pr-14 pl-6">
          <div className="min-w-0 flex-1">
            <DialogTitle>
              <span className="text-lg leading-6 font-semibold">
                {SCREEN_TITLE}
              </span>
            </DialogTitle>
          </div>
          <span className="text-body text-ink-faint">{read}</span>
          {refresh}
          {full ? add : null}
        </div>
      )}
      {full ? (
        <Tabs
          value={tab}
          onValueChange={(value) => onTab(value as ClaudeAccountsTab)}
          className="flex min-h-0 flex-1 flex-col"
        >
          {narrow ? (
            <div className="shrink-0 px-4 pt-3">
              <SegmentedList className="w-full group-data-horizontal/tabs:h-12.5">
                <SegmentedTrigger value="accounts">
                  {TAB_ACCOUNTS_PHONE}
                </SegmentedTrigger>
                <SegmentedTrigger value="projects">
                  {TAB_PROJECTS}
                </SegmentedTrigger>
              </SegmentedList>
            </div>
          ) : (
            <div className="shrink-0 border-b border-edge px-6">
              <TabsList variant="line">
                <TabsTrigger value="accounts" icon={false}>
                  {TAB_ACCOUNTS_WIDE}
                </TabsTrigger>
                <TabsTrigger value="projects" icon={false}>
                  {TAB_PROJECTS}
                </TabsTrigger>
              </TabsList>
            </div>
          )}
          <div
            className={cn(
              'min-h-0 flex-1 overflow-y-auto overscroll-contain',
              narrow ? 'px-4 pt-1 pb-4' : 'px-6 pt-3 pb-5',
            )}
          >
            <TabsContent value="accounts">
              <AccountsTab
                data={data}
                actions={actions}
                now={now}
                narrow={narrow}
              />
            </TabsContent>
            <TabsContent value="projects">
              <ProjectsTab
                data={data}
                narrow={narrow}
                onOpenProject={onOpenProject}
              />
            </TabsContent>
          </div>
          {narrow && tab === 'accounts' ? (
            <div className="grid shrink-0 border-t border-edge px-4 pt-3 pb-3">
              {add}
              <span aria-hidden className="h-[env(safe-area-inset-bottom)]" />
            </div>
          ) : null}
        </Tabs>
      ) : (
        <div className={narrow ? 'p-4' : 'px-6 py-5'}>
          <ClaudeAccountsGateNotice gate={data.gate} />
        </div>
      )}
      {actions.dialogs}
    </div>
  )
}

/**
 * "Claude Code accounts" (§4.3.1, D136): a wide dialog, the whole screen on a
 * phone, from Settings › Chat, the picker's "Open in Settings", the account chip and
 * the limit card's "Other…". Tabs "Accounts and usage" ("Accounts" on a
 * phone) and "Projects"; a project's row opens its dialog on the account.
 */
export function ClaudeAccountsDialog({
  open,
  onOpenChange,
  initialTab = 'accounts',
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  initialTab?: ClaudeAccountsTab
}) {
  const realBackend = getDefaultBackend().id === 'real'
  const data = useClaudeAccounts(realBackend && open, { splits: open })
  const narrow = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const popupRef = useRef<HTMLDivElement>(null)
  const [tab, setTab] = useState<ClaudeAccountsTab>(initialTab)
  const [editing, setEditing] = useState<ChatProject | null>(null)
  useEffect(() => {
    if (open) setTab(initialTab)
  }, [open, initialTab])
  // A fresh reading on every opening.
  useEffect(() => {
    if (open && data.gate === 'full') void refreshClaudeAccounts()
  }, [open, data.gate])
  return (
    <>
      <Dialog open={open} onOpenChange={onOpenChange}>
        <PanelDialogContent
          data-claude-accounts-dialog=""
          variant={narrow ? 'screen' : 'default'}
          ref={popupRef}
          // Not the first button: its tooltip would open with the dialog.
          initialFocus={popupRef}
          showCloseButton={!narrow}
          className={
            narrow
              ? undefined
              : 'flex max-h-[calc(100dvh-2rem)] flex-col overflow-hidden [--dialog-max-width:min(65rem,calc(100vw-2rem))]'
          }
        >
          <AccountsScreen
            data={data}
            tab={tab}
            onTab={setTab}
            narrow={narrow}
            onClose={() => onOpenChange(false)}
            onOpenProject={setEditing}
          />
        </PanelDialogContent>
      </Dialog>
      {editing ? (
        <ProjectAccountEditor
          project={editing}
          onClose={() => setEditing(null)}
        />
      ) : null}
    </>
  )
}

/** A project's dialog, opened from the Projects tab on its account section. */
function ProjectAccountEditor({
  project,
  onClose,
}: {
  project: ChatProject
  onClose: () => void
}) {
  const chatProjects = useChatProjects(getDefaultBackend().id === 'real')
  const ctx = useConversationsCtxOptional()
  return (
    <ProjectDialog
      open
      onOpenChange={(next) => {
        if (!next) onClose()
      }}
      project={project}
      projects={chatProjects.projects}
      conversations={ctx?.conversations ?? []}
      initialSection="account"
    />
  )
}

/** The chat pane's one "Claude Code accounts" dialog, answering `requestClaudeAccountsDialog`. */
export function ClaudeAccountsDialogHost() {
  const [open, setOpen] = useState(false)
  // Mounted from the first request on: a chat pane that never opens it
  // reads nothing.
  const [mounted, setMounted] = useState(false)
  const [tab, setTab] = useState<ClaudeAccountsTab>('accounts')
  useEffect(
    () =>
      onClaudeAccountsDialogRequest((next) => {
        setTab(next)
        setMounted(true)
        setOpen(true)
      }),
    [],
  )
  return mounted ? (
    <ClaudeAccountsDialog open={open} onOpenChange={setOpen} initialTab={tab} />
  ) : null
}

/**
 * The model picker's Claude Code page (§4.3.1): the account cards above
 * today's content, then "Open in Settings" (the full screen). Short of the
 * whole feature, the §4.3.6 notice; nothing on an engine without
 * `harness::retry`.
 */
export function ClaudeCodeAccountsSection() {
  const realBackend = getDefaultBackend().id === 'real'
  const data = useClaudeAccounts(realBackend, { splits: true })
  const actions = useAccountActions(data)
  const now = useUsageNow()
  const [ownOpen, setOwnOpen] = useState(false)
  if (data.gate === 'none') return null
  if (data.gate !== 'full') {
    return (
      <div className="pt-2 pb-4">
        <ClaudeAccountsGateNotice gate={data.gate} />
      </div>
    )
  }
  return (
    <section
      aria-label={SCREEN_TITLE}
      data-claude-code-accounts=""
      className="flex flex-col gap-3 pt-2 pb-5"
    >
      <AccountsStatus data={data} actions={actions} />
      <AccountCards
        data={data}
        actions={actions}
        splits
        layout="stack"
        time={{ now }}
      />
      <div>
        <Button
          size="sm"
          variant="secondary"
          onClick={() => {
            // The chat pane's dialog when there is one; else this page's.
            if (!requestClaudeAccountsDialog()) setOwnOpen(true)
          }}
        >
          <Users aria-hidden />
          {OPEN_IN_SETTINGS}
        </Button>
      </div>
      {actions.dialogs}
      {ownOpen ? <ClaudeAccountsDialog open onOpenChange={setOwnOpen} /> : null}
    </section>
  )
}
