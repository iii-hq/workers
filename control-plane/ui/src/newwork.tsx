/**
 * New work and Assign to an agent (review 2.5): a window that opens on the instruction. What it needs has a visible
 * default in the footer of the same box: the project in view, the default agent, no ticket. "Every…" makes a schedule
 * of it, from two pickers or from a line that says it ("weekdays at 9, summarise open PRs").
 */

import {
  BottomSheet,
  BottomSheetContent,
  BottomSheetDescription,
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  type Host,
  Input,
  Kbd,
  Popover,
  PopoverContent,
  PopoverTrigger,
  SegmentedControl,
  Selector,
  StatusPanel,
} from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { Bot, ChevronDown, Clock, Folder, LoaderCircle, Play, Ticket } from '@iii-workers/icons'
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'
import { createProject, fetchAgents, startWork } from './api-company'
import type { NewWorkContext } from './chat-slots'
import { assignInstruction, canStart, defaultProject, projectLetter, refusalCodeOf, startRefusal, ticketChoices, ticketColumn, ticketKey, workRequest } from './company'
import { EVERY_MORNING, expressionOf, heard, sayForm } from './schedules-model'
import type { ActivitySummary, AgentProfile, ProjectRow } from './types'
import { browserClock, EveryPicker, NextDays, viewerZone, type When } from './when'

const FOLDER = '__folder'
const DEFAULT_AGENT = '__default'

export interface WorkMade {
  /** The agent's session, or the schedule. */
  activityId: string | null
  scheduled: boolean
  /** The key of the ticket it was assigned under. */
  ticket: string | null
}

export interface NewWorkProps {
  host: Host
  mode: 'new' | 'assign'
  onClose: () => void
  projects: ProjectRow[]
  active: ActivitySummary[]
  /** The project in view (the filter or the selected row). */
  projectInView?: string | null
  /** In `assign` mode the ticket; in `new` mode the ticket of the selected row. */
  ticket?: ActivitySummary | null
  /** What another place already filled in: "Edit in New work" in the chat, Run again. */
  from?: Partial<NewWorkContext>
  phone: boolean
  offline: boolean
  onMade: (made: WorkMade) => void
  /** "Show it" after `has_agent`. */
  onShowTicket: (ticketId: string) => void
  /** The page's way to Models, for `no_default_model`. */
  onOpenModels: () => void
}

/** One-shot read of the agent profiles; the window works with only the default agent when it fails. */
function useAgentProfiles(host: Host): AgentProfile[] {
  const [agents, setAgents] = useState<AgentProfile[]>([])
  useEffect(() => {
    let stale = false
    fetchAgents(host.iii)
      .then((all) => !stale && setAgents(all.filter((a) => a.id && !a.hidden)))
      .catch(() => undefined)
    return () => {
      stale = true
    }
  }, [host])
  return agents
}

function AgentPicker({ agents, value, onChange, disabled }: { agents: AgentProfile[]; value: string | null; onChange: (id: string | null) => void; disabled: boolean }) {
  const [open, setOpen] = useState(false)
  const tiles = [
    { id: DEFAULT_AGENT, name: 'Default agent', detail: "This machine's default", logo: null as string | null | undefined },
    ...agents.map((a) => ({ id: a.id, name: a.name || a.id, detail: a.model || a.description || 'A profile from Chat', logo: a.logo })),
  ]
  const chosen = tiles.find((t) => t.id === (value ?? DEFAULT_AGENT)) ?? { ...tiles[0], name: value ?? 'Default agent' }
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger className="cp-nw-pk" disabled={disabled} aria-label={`Agent: ${chosen.name}. Change agent`}>
        <span className="cp-nw-pk-i" aria-hidden="true">
          {chosen.logo || <Bot size={16} />}
        </span>
        <span className="cp-ui-trunc">{chosen.name}</span>
        <ChevronDown size={16} />
      </PopoverTrigger>
      <PopoverContent align="start" className="cp-nw-agents">
        <div className="cp-co-tiles" role="radiogroup" aria-label="Agent">
          {tiles.map((t) => (
            <button
              key={t.id}
              type="button"
              role="radio"
              aria-checked={chosen.id === t.id}
              className={`cp-co-tile ${chosen.id === t.id ? 'is-on' : ''}`}
              onClick={() => {
                onChange(t.id === DEFAULT_AGENT ? null : t.id)
                setOpen(false)
              }}
            >
              <span className="cp-co-tile-g" aria-hidden="true">
                {t.logo || <Bot size={16} />}
              </span>
              <span className="cp-co-tile-n cp-ui-trunc">{t.name}</span>
              <span className="cp-co-tile-d cp-ui-trunc">{t.detail}</span>
            </button>
          ))}
        </div>
      </PopoverContent>
    </Popover>
  )
}

export function NewWork({ host, mode, onClose, projects, active, projectInView = null, ticket = null, from, phone, offline, onMade, onShowTicket, onOpenModels }: NewWorkProps) {
  const fixed = mode === 'assign' ? ticket : null
  const [project, setProject] = useState(() => fixed?.project_id ?? from?.project_id ?? ticket?.project_id ?? defaultProject(projectInView, projects, active))
  const [folderMode, setFolderMode] = useState(projects.length === 0)
  const [folder, setFolder] = useState('')
  const [agent, setAgent] = useState<string | null>(from?.agent ?? null)
  const [ticketId, setTicketId] = useState<string | null>(ticket?.id ?? null)
  const [text, setText] = useState(from?.instruction ?? (fixed ? assignInstruction(fixed) : ''))
  const [every, setEvery] = useState(false)
  const [picked, setPicked] = useState<When>(() => ({ form: EVERY_MORNING, timezone: viewerZone() }))
  const [starting, setStarting] = useState(false)
  const [problem, setProblem] = useState<ReturnType<typeof startRefusal> | null>(null)
  const box = useRef<HTMLTextAreaElement>(null)
  const folderBox = useRef<HTMLInputElement>(null)
  const agents = useAgentProfiles(host)

  // A line that says when: the pickers show what it says, and only the rest goes to the agent.
  const said = useMemo(() => {
    const now = Date.now()
    return fixed ? null : heard(text, browserClock(now), now, Intl.supportedValuesOf('timeZone'))
  }, [text, fixed])
  const when: When = said ?? picked
  const written = expressionOf(when.form)
  const message = every && said ? said.task : text.trim()
  const choices = useMemo(() => ticketChoices(folderMode ? null : project, active), [folderMode, project, active])
  const tickets = [
    { label: 'To do', options: choices.todo.map((t) => ({ value: t.id, label: t.name })) },
    { label: 'In progress', options: choices.progress.map((p) => ({ value: p.ticket.id, label: p.ticket.name, description: p.hasAgent ? 'has an agent' : ticketColumn(p.ticket) })) },
  ].filter((g) => g.options.length > 0)
  const nameOf = (id: string | null) => projects.find((p) => p.id === id)?.name || id || 'Choose a project'
  const ready = canStart({ project: folderMode ? null : project, folder, agent, ticket: ticketId, instruction: message }, mode) && !offline && (!every || 'expression' in written)

  const start = async () => {
    if (!ready || starting) return
    setStarting(true)
    setProblem(null)
    try {
      const projectId = folderMode ? await createProject(host.iii, folder.trim()) : project
      if (!projectId) throw new Error('invalid_input: no project')
      const rule = every && 'expression' in written ? { expression: written.expression, timezone: when.timezone } : null
      const out = await startWork(host.iii, workRequest({ project: projectId, message, agent, ticket: ticketId, when: rule }))
      const under = ticketId && !every ? active.find((a) => a.id === ticketId) : null
      onMade({ activityId: out.activity_id ?? null, scheduled: every, ticket: under ? ticketKey(under) : null })
    } catch (cause) {
      const why = errorMessage(cause)
      setProblem(startRefusal(refusalCodeOf(errorCode(cause), why), why, every))
      setStarting(false)
    }
  }

  const action = problem?.action
  const way = {
    show: ticketId ? { label: 'Show it', go: () => onShowTicket(ticketId) } : null,
    workers: { label: 'Open workers', go: () => host.panels?.openScreen?.({ screen: 'workers', relativeTo: 'ext:control-plane' }) },
    models: { label: 'Choose a model', go: onOpenModels },
    folder: {
      label: 'Choose a folder',
      go: () => {
        setFolderMode(true)
        setTimeout(() => folderBox.current?.focus(), 0)
      },
    },
  }[action ?? 'show']

  const title = fixed ? `Assign ${ticketKey(fixed)} to an agent` : 'New work'
  const about = fixed ? `The agent starts under the ticket in ${nameOf(project)}.` : 'Start an agent on this machine, now or on a schedule.'
  const [verb, busy, Icon] = every ? ['Schedule', 'Scheduling', Clock] : fixed ? ['Assign', 'Assigning', Play] : ['Start', 'Starting', Play]
  const mark = (name: string) => <i className="cp-nw-mark">{projectLetter(name)}</i>

  const body = (
    <div
      className={`cp-nw ${phone ? 'is-phone' : ''}`}
      onKeyDown={(e) => {
        if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') {
          e.preventDefault()
          void start()
        }
      }}
    >
      <div className="cp-nw-box">
        <textarea
          ref={box}
          value={text}
          disabled={starting}
          aria-label="What should it do?"
          placeholder={every ? 'What should it do? “Weekdays at 9, summarise open PRs” works too' : 'What should it do?'}
          onChange={(e) => setText(e.target.value)}
        />
        <div className="cp-nw-f">
          {fixed ? (
            <span className="cp-nw-pk is-fixed">
              {mark(nameOf(project))}
              <span className="cp-ui-trunc">{nameOf(project)}</span>
            </span>
          ) : (
            <Selector
              className="cp-nw-sel"
              aria-label={`Project: ${folderMode ? 'a folder' : nameOf(project)}. Change project`}
              value={folderMode ? FOLDER : (project ?? undefined)}
              placeholder="Choose a project"
              searchPlaceholder="Search projects"
              triggerIcon={folderMode ? <Folder size={16} /> : mark(nameOf(project))}
              options={[...projects.map((p) => ({ value: p.id, label: p.name || p.id })), { value: FOLDER, label: 'Choose a folder…' }]}
              disabled={starting}
              onChange={(v) => {
                setTicketId(null)
                setFolderMode(v === FOLDER)
                if (v !== FOLDER) setProject(v)
                else setTimeout(() => folderBox.current?.focus(), 0)
              }}
            />
          )}
          <AgentPicker agents={agents} value={agent} onChange={setAgent} disabled={starting} />
          {fixed ? (
            <span className="cp-nw-pk is-fixed">
              <Ticket size={16} />
              {ticketKey(fixed)}
            </span>
          ) : (
            !every &&
            tickets.length > 0 && (
              <Selector
                className={`cp-nw-sel is-ticket ${ticketId ? 'is-on' : ''}`}
                aria-label={ticketId ? `Ticket: ${active.find((a) => a.id === ticketId)?.name ?? ''}. Change ticket` : 'Add a ticket'}
                value={ticketId ?? undefined}
                placeholder="Ticket"
                searchPlaceholder="Search tickets"
                triggerIcon={<Ticket size={16} />}
                groups={tickets}
                allowEmpty={ticketId != null}
                emptyLabel="No ticket"
                onClear={() => setTicketId(null)}
                disabled={starting}
                onChange={setTicketId}
              />
            )
          )}
        </div>
      </div>
      {folderMode && (
        <div className="cp-nw-folder">
          <Input ref={folderBox} value={folder} onChange={setFolder} disabled={starting} aria-label="Folder" placeholder="/path/to/the/folder" />
          <span className="cp-ui-meta">{projects.length === 0 ? 'This machine has no projects yet. This folder becomes one.' : 'This folder becomes a project.'}</span>
        </div>
      )}
      {!fixed && (
        <div className="cp-nw-when">
          <SegmentedControl<'now' | 'every'>
            aria-label="When"
            variant="radio"
            value={every ? 'every' : 'now'}
            onChange={(v) => setEvery(v === 'every')}
            options={[
              { value: 'now', label: 'Now', icon: false },
              { value: 'every', label: 'Every…', icon: false },
            ]}
          />
          {every ? (
            <EveryPicker
              when={when}
              disabled={starting}
              onWhen={(next) => {
                // The pickers have the last word: what the line said about when leaves it.
                if (said) setText(said.task)
                setPicked(next)
              }}
            />
          ) : (
            said && (
              <Button size="sm" variant="ghost" onClick={() => setEvery(true)}>
                <Clock size={16} />
                {sayForm(said.form, said.timezone, viewerZone())}
              </Button>
            )
          )}
        </div>
      )}
      {every && (
        <div className="cp-nw-days">
          <NextDays host={host} when={when} />
          {said && <p className="cp-ui-meta">{`Each time, the agent is told: “${said.task}”`}</p>}
        </div>
      )}
      {(problem || offline) && (
        <div className="cp-nw-note">
          {problem ? (
            <StatusPanel
              variant="alert"
              role="alert"
              headline={problem.headline}
              detail={problem.detail}
              action={
                action && way ? (
                  <Button size="sm" variant="secondary" onClick={way.go}>
                    {way.label}
                  </Button>
                ) : undefined
              }
            />
          ) : (
            <StatusPanel variant="alert" headline="Can't reach iii" detail="Nothing can start until it's back. What you typed stays here." />
          )}
        </div>
      )}
      <footer className="cp-nw-go">
        {!phone && <Kbd>⌘↵</Kbd>}
        <Button size={phone ? 'lg' : 'md'} variant="primary" disabled={!ready || starting} onClick={() => void start()}>
          {starting ? <LoaderCircle size={16} className="iii-ui-spin" aria-hidden="true" /> : <Icon size={16} />}
          {starting ? busy : verb}
        </Button>
      </footer>
    </div>
  )

  const close = (open: boolean) => {
    if (!open && !starting) onClose()
  }
  return <Window phone={phone} title={title} about={about} onOpenChange={close} first={box}>{body}</Window>
}

/** A window on a desk, a sheet on a phone. */
function Window({ phone, title, about, onOpenChange, first, children }: { phone: boolean; title: string; about: string; onOpenChange: (open: boolean) => void; first: React.RefObject<HTMLTextAreaElement | null>; children: ReactNode }) {
  // The sheet has no `initialFocus`: the instruction takes it once the sheet has given it to its first button.
  useEffect(() => {
    if (!phone) return
    const timer = setTimeout(() => first.current?.focus({ preventScroll: true }), 50)
    return () => clearTimeout(timer)
  }, [phone, first])
  if (phone)
    return (
      <BottomSheet open onOpenChange={onOpenChange}>
        <BottomSheetContent heading={title}>
          <BottomSheetDescription className="cp-ui-vh">{about}</BottomSheetDescription>
          {children}
        </BottomSheetContent>
      </BottomSheet>
    )
  return (
    <Dialog open onOpenChange={onOpenChange}>
      <DialogContent className="cp-nw-dialog" initialFocus={first}>
        <DialogTitle className="cp-nw-h">{title}</DialogTitle>
        <DialogDescription className="cp-ui-vh">{about}</DialogDescription>
        {children}
      </DialogContent>
    </Dialog>
  )
}
