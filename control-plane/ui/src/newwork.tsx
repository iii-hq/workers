/**
 * New work and Assign to agent (empresa §2, board C3).
 *
 * `<NewWorkDialog host mode open onClose projects active projectInView? ticket? narrow? offline? ticketsError? onStarted onShowTicket? onOpenModels? />`
 * - `mode 'new'`: Project (with "Choose a folder…" as a typed path), Agent tiles, optional Ticket, Instruction.
 * - `mode 'assign'`: `ticket` is fixed, the project is the ticket's, the instruction is drafted.
 * - `narrow`: not a Dialog but a drill-in (breadcrumb "Work / New work", a bottom bar); the page renders
 *   it in place of the list when `open`.
 * - `onStarted(info)`: the dialog closes itself; the page shows `<StartedPanel info onOpenChat onClose />` in
 *   the result slot and selects the new row.
 * Refusals the control plane really gives are each their own sentence (`startRefusal`); nothing is queued.
 */

import {
  Breadcrumb,
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  Eyebrow,
  type Host,
  IconButton,
  Input,
  Kbd,
  Select,
  ShadcnTextarea,
  StatusPanel,
} from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { ArrowLeft, Bot, Folder, LoaderCircle, X } from '@iii-workers/icons'
import { useEffect, useMemo, useRef, useState } from 'react'
import { createProject, fetchAgents, startWork } from './api-company'
import {
  assignInstruction,
  canStart,
  defaultProject,
  type NewWorkDraft,
  refusalCodeOf,
  startRefusal,
  ticketChoices,
  ticketColumn,
  ticketKey,
  ticketTitle,
} from './company'
import type { ActivitySummary, AgentProfile, ProjectRow, WorkStartRequest } from './types'

const FOLDER = '__folder'
const NO_TICKET = '__none'
const DEFAULT_AGENT = '__default'
/** The ticket list is searchable past this many. */
const SEARCH_FROM = 8

export interface StartedInfo {
  mode: 'new' | 'assign'
  activity_id?: string
  session_id?: string
  command_id?: string
  projectName: string
  ticketKey: string | null
}

export interface NewWorkProps {
  host: Host
  mode: 'new' | 'assign'
  open: boolean
  onClose: () => void
  projects: ProjectRow[]
  active: ActivitySummary[]
  /** The project in view (the filter or the selected row). */
  projectInView?: string | null
  /** In `assign` mode the ticket; in `new` mode the ticket of the selected row. */
  ticket?: ActivitySummary | null
  narrow?: boolean
  offline?: boolean
  /** The kanban worker did not answer. */
  ticketsError?: boolean
  onStarted: (info: StartedInfo) => void
  /** "Show it" after `has_agent`. */
  onShowTicket?: (ticketId: string) => void
  /** The page's way to Models, for `no_default_model`. */
  onOpenModels?: () => void
}

type Problem = ReturnType<typeof startRefusal> | { headline: string; detail: string; action?: undefined }

/** One-shot read of the agent profiles; the dialog works with only the default agent when it fails. */
function useAgentProfiles(host: Host, enabled: boolean): { agents: AgentProfile[]; loaded: boolean } {
  const [state, setState] = useState<{ agents: AgentProfile[]; loaded: boolean }>({ agents: [], loaded: false })
  useEffect(() => {
    if (!enabled) return
    let stale = false
    fetchAgents(host.iii)
      .then((agents) => !stale && setState({ agents: agents.filter((a) => a.id), loaded: true }))
      .catch(() => !stale && setState({ agents: [], loaded: true }))
    return () => {
      stale = true
    }
  }, [host, enabled])
  return state
}

function AgentTiles({ agents, value, onChange, disabled }: { agents: AgentProfile[]; value: string; onChange: (id: string) => void; disabled: boolean }) {
  const tiles = [{ id: DEFAULT_AGENT, name: 'Default agent', detail: "This machine's default", logo: null as string | null | undefined }].concat(
    agents.map((a) => ({ id: a.id, name: a.name || a.id, detail: a.model || a.description || 'A profile from Chat', logo: a.logo })),
  )
  return (
    <div className="cp-co-tiles" role="radiogroup" aria-label="Agent">
      {tiles.map((t) => (
        <button key={t.id} type="button" role="radio" aria-checked={value === t.id} disabled={disabled} className={`cp-co-tile ${value === t.id ? 'is-on' : ''}`} onClick={() => onChange(t.id)}>
          <span className="cp-co-tile-g" aria-hidden="true">
            {t.logo ? t.logo : <Bot size={16} />}
          </span>
          <span className="cp-co-tile-n cp-ui-trunc">{t.name}</span>
          <span className="cp-co-tile-d cp-ui-trunc">{t.detail}</span>
        </button>
      ))}
    </div>
  )
}

export function NewWorkDialog(props: NewWorkProps) {
  // A fresh form each time it opens.
  return props.open ? <Form {...props} /> : null
}

function Form({ host, mode, onClose, projects, active, projectInView = null, ticket = null, narrow, offline, ticketsError, onStarted, onShowTicket, onOpenModels }: NewWorkProps) {
  const fixedTicket = mode === 'assign' ? ticket : null
  const fixedProject = fixedTicket?.project_id ?? null
  const initialProject = fixedProject ?? ticket?.project_id ?? defaultProject(projectInView, projects, active)
  const [draft, setDraft] = useState<NewWorkDraft>({
    project: initialProject,
    folder: '',
    agent: null,
    ticket: ticket?.id ?? null,
    instruction: fixedTicket ? assignInstruction(fixedTicket) : '',
  })
  const [folderMode, setFolderMode] = useState(projects.length === 0)
  const [search, setSearch] = useState('')
  const [starting, setStarting] = useState(false)
  const [problem, setProblem] = useState<Problem | null>(null)
  const folderInput = useRef<HTMLInputElement | null>(null)
  const { agents } = useAgentProfiles(host, true)

  const projectName = (id: string | null) => projects.find((p) => p.id === id)?.name ?? (id ? id : 'this folder')
  const choices = useMemo(() => ticketChoices(folderMode ? null : draft.project, active), [folderMode, draft.project, active])
  const searchable = choices.todo.length + choices.progress.length > SEARCH_FROM
  const matches = (t: ActivitySummary) => !search || t.name.toLowerCase().includes(search.toLowerCase())
  const picked = [...choices.todo, ...choices.progress.map((p) => p.ticket)].find((t) => t.id === draft.ticket) ?? (mode === 'assign' ? ticket : null)

  const startable = canStart({ ...draft, project: folderMode ? null : draft.project }, mode) && !offline
  const set = (patch: Partial<NewWorkDraft>) => setDraft((d) => ({ ...d, ...patch }))

  const start = async () => {
    if (!startable || starting) return
    setStarting(true)
    setProblem(null)
    try {
      let projectId = draft.project
      if (folderMode) projectId = await createProject(host.iii, draft.folder.trim())
      if (!projectId) throw new Error('invalid_input: no project')
      const request: WorkStartRequest = {
        project_id: projectId,
        kind: 'agent.session',
        input: { message: draft.instruction.trim(), ...(draft.agent ? { agent: draft.agent } : {}) },
        ...(draft.ticket ? { ticket_id: draft.ticket } : {}),
      }
      const out = await startWork(host.iii, request)
      onStarted({
        mode,
        activity_id: out.activity_id,
        session_id: out.session_id,
        command_id: out.command_id,
        projectName: folderMode ? projectName(projectId) : projectName(projectId),
        ticketKey: picked ? ticketKey(picked) : null,
      })
      onClose()
    } catch (cause) {
      const message = errorMessage(cause)
      setProblem(startRefusal(refusalCodeOf(errorCode(cause), message), message))
      setStarting(false)
    }
  }

  const title = mode === 'assign' && fixedTicket ? `Assign ${ticketKey(fixedTicket)} to an agent` : 'New work'
  const description =
    mode === 'assign' && fixedTicket
      ? `The agent starts under the ticket in ${projectName(fixedProject)}.`
      : 'Start an agent on this machine.'
  const verb = mode === 'assign' ? 'Assign' : 'Start'

  const projectOptions = [
    ...projects.map((p) => ({ value: p.id, label: p.name || p.id })),
    { value: FOLDER, label: 'Choose a folder…' },
  ]
  const ticketGroups = [
    choices.todo.filter(matches).length > 0 && {
      label: `To do in ${projectName(draft.project)}`,
      options: choices.todo.filter(matches).slice(0, SEARCH_FROM * 2).map((t) => ({ value: t.id, label: t.name })),
    },
    choices.progress.filter((p) => matches(p.ticket)).length > 0 && {
      label: 'In progress',
      options: choices.progress.filter((p) => matches(p.ticket)).slice(0, SEARCH_FROM * 2).map((p) => ({ value: p.ticket.id, label: p.ticket.name, description: p.hasAgent ? 'has an agent' : ticketColumn(p.ticket) })),
    },
  ].filter(Boolean) as { label: string; options: { value: string; label: string; description?: string }[] }[]

  const fields = (
    <div className="cp-co-fields">
      {problem && (
        <StatusPanel
          variant="alert"
          headline={problem.headline}
          detail={problem.detail}
          action={
            problem.action === 'show' && draft.ticket && onShowTicket ? (
              <Button size="sm" variant="secondary" onClick={() => onShowTicket(draft.ticket as string)}>
                Show it
              </Button>
            ) : problem.action === 'workers' ? (
              <Button size="sm" variant="secondary" onClick={() => host.panels?.openScreen?.({ screen: 'workers', relativeTo: 'ext:control-plane' })}>
                Open workers
              </Button>
            ) : problem.action === 'models' && onOpenModels ? (
              <Button size="sm" variant="secondary" onClick={onOpenModels}>
                Choose a model
              </Button>
            ) : problem.action === 'folder' ? (
              <Button
                size="sm"
                variant="secondary"
                onClick={() => {
                  setFolderMode(true)
                  setTimeout(() => folderInput.current?.focus(), 0)
                }}
              >
                Choose a folder
              </Button>
            ) : undefined
          }
        />
      )}
      {offline && <StatusPanel variant="alert" headline="Can't reach iii" detail="Nothing can start until it's back. What you typed stays here." />}

      <div className="cp-co-field">
        <Eyebrow>Project</Eyebrow>
        {fixedTicket ? (
          <span className="cp-co-fixed">
            <Folder size={16} aria-hidden="true" />
            {projectName(fixedProject)}
          </span>
        ) : (
          <>
            <Select
              aria-label="Project"
              value={folderMode ? FOLDER : (draft.project ?? undefined)}
              placeholder="Choose a project"
              options={projectOptions}
              disabled={starting}
              onChange={(v) => {
                if (v === FOLDER) {
                  setFolderMode(true)
                  set({ ticket: null })
                } else {
                  setFolderMode(false)
                  set({ project: v, ticket: null })
                }
              }}
            />
            {folderMode && (
              <>
                <Input ref={folderInput} value={draft.folder} onChange={(v) => set({ folder: v })} disabled={starting} aria-label="Folder" placeholder="/path/to/the/folder" />
                <p className="cp-ui-desc">
                  {projects.length === 0 ? 'This machine has no projects yet. The folder you choose becomes one.' : 'The folder you choose becomes a project.'}
                </p>
              </>
            )}
          </>
        )}
      </div>

      <div className="cp-co-field">
        <Eyebrow>Agent</Eyebrow>
        <AgentTiles agents={agents} value={draft.agent ?? DEFAULT_AGENT} disabled={starting} onChange={(id) => set({ agent: id === DEFAULT_AGENT ? null : id })} />
      </div>

      {fixedTicket ? (
        <div className="cp-co-field">
          <Eyebrow>Ticket</Eyebrow>
          <span className="cp-co-fixed">
            <b>{ticketKey(fixedTicket)}</b> {ticketTitle(fixedTicket)} · {projectName(fixedProject)} · {ticketColumn(fixedTicket)}
          </span>
        </div>
      ) : (
        <div className="cp-co-field">
          <Eyebrow>Ticket (optional)</Eyebrow>
          {ticketsError ? (
            <p className="cp-ui-desc">Couldn't load tickets: the kanban worker is disconnected. You can start without one.</p>
          ) : choices.todo.length + choices.progress.length === 0 ? (
            <p className="cp-ui-desc">{folderMode ? 'A new project has no tickets yet.' : 'This project has no tickets.'}</p>
          ) : (
            <>
              {searchable && <Input value={search} onChange={setSearch} aria-label="Search tickets" placeholder="Search tickets" disabled={starting} />}
              <Select
                aria-label="Ticket"
                value={draft.ticket ?? undefined}
                placeholder="No ticket"
                groups={ticketGroups}
                allowEmpty
                emptyLabel="No ticket"
                onClear={() => set({ ticket: null })}
                disabled={starting}
                onChange={(v) => set({ ticket: v === NO_TICKET ? null : v })}
              />
              {searchable && ticketGroups.reduce((n, g) => n + g.options.length, 0) >= SEARCH_FROM * 2 && <p className="cp-ui-desc">More · keep typing</p>}
              {draft.ticket && <p className="cp-ui-desc">The agent starts under the ticket, and the ticket moves to In progress.</p>}
            </>
          )}
        </div>
      )}

      <div className="cp-co-field">
        <Eyebrow>Instruction</Eyebrow>
        <ShadcnTextarea
          rows={4}
          value={draft.instruction}
          disabled={starting}
          aria-label="Instruction"
          placeholder="What should it do?"
          onChange={(e) => set({ instruction: e.target.value })}
          onKeyDown={(e) => {
            if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') {
              e.preventDefault()
              void start()
            }
          }}
        />
      </div>
      <p className="cp-co-foot">
        <Folder size={16} aria-hidden="true" />
        {`Runs on this machine in ${folderMode ? 'the new project' : projectName(draft.project)}'s folder, under this machine's limits and policies.`}
      </p>
    </div>
  )

  const buttons = (
    <>
      <Button variant="ghost" onClick={onClose} disabled={starting}>
        Cancel
      </Button>
      <Button variant="primary" disabled={!startable || starting} onClick={() => void start()}>
        {starting ? (
          <>
            <LoaderCircle size={16} className="iii-ui-spin" aria-hidden="true" />
            {mode === 'assign' ? 'Assigning' : 'Starting'}
          </>
        ) : (
          <>
            {verb} <Kbd>⌘↵</Kbd>
          </>
        )}
      </Button>
    </>
  )

  if (narrow) {
    return (
      <section className="cp-co-drill" aria-label={title}>
        <div className="cp-co-drill-bar">
          <IconButton label="Back to Work" size="touch" variant="ghost" onClick={onClose}>
            <ArrowLeft size={16} />
          </IconButton>
          <Breadcrumb items={[{ label: 'Work', onClick: onClose }, { label: mode === 'assign' && fixedTicket ? `Assign ${ticketKey(fixedTicket)}` : 'New work' }]} />
        </div>
        <h2 className="cp-co-drill-t">{title}</h2>
        <p className="cp-ui-desc">{description}</p>
        {fields}
        <div className="cp-co-drill-act">{buttons}</div>
      </section>
    )
  }

  return (
    <Dialog open onOpenChange={(o) => !o && !starting && onClose()}>
      <DialogContent className="cp-co-dialog">
        <DialogTitle>{title}</DialogTitle>
        <DialogDescription>{description}</DialogDescription>
        {fields}
        <div className="cp-co-dialog-act">{buttons}</div>
      </DialogContent>
    </Dialog>
  )
}

/** The green panel in the result slot after a start: "Started Agent session in Project A". */
export function StartedPanel({ info, onOpenChat, onClose }: { info: StartedInfo; onOpenChat?: () => void; onClose: () => void }) {
  const accepted = info.mode === 'assign' || info.command_id != null
  return (
    <StatusPanel
      variant="success"
      headline={accepted && !info.session_id ? `Assigned ${info.ticketKey ?? 'the ticket'} in ${info.projectName}` : `Started Agent session in ${info.projectName}`}
      detail={info.ticketKey ? `It runs under ${info.ticketKey}, and the ticket is In progress.` : `It runs in ${info.projectName}'s folder.`}
      action={
        <span className="cp-ui-hrow is-tight">
          {onOpenChat && info.session_id && (
            <Button size="sm" variant="secondary" onClick={onOpenChat}>
              Open chat
            </Button>
          )}
          <IconButton label="Dismiss" size="sm" variant="ghost" onClick={onClose}>
            <X size={16} />
          </IconButton>
        </span>
      }
    />
  )
}
