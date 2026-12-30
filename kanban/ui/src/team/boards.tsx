import {
  type ExtensionIii,
  type Host,
  type PageRenderProps,
  ShadcnButton,
  ShadcnDropdownMenu,
  ShadcnDropdownMenuContent,
  ShadcnDropdownMenuGroup,
  ShadcnDropdownMenuItem,
  ShadcnDropdownMenuRadioGroup,
  ShadcnDropdownMenuRadioItem,
  ShadcnDropdownMenuSeparator,
  ShadcnDropdownMenuTrigger,
  StatusDot,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { usePaneState } from '@iii-dev/console-ui/hooks'
import { ChevronsUpDown, Users } from '@iii-workers/icons'
import {
  Activity,
  type ComponentType,
  createContext,
  type ReactNode,
  type RefObject,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { onBoard, subscribeChanges } from '../page-state'
import { api, CONFIG_EVENT, type RemoteInfo, type Which } from '../shared'
import { Notice } from '../ui/feedback'
import { JoinDialog } from './join-dialog'
import { ShareDialog, type ShareWhat } from './share-dialog'
import { TeamDialog } from './team-dialog'

/** What a board opens with when it is reached for something: a ticket, or a project. */
export type Opening = { ticket?: string; project?: string }

/** Which board a pane is on, and what there is to do about the other one. */
export type Boards = {
  client: ExtensionIii
  identity?: string
  which: Which
  /** The team board this machine opened; null without one, undefined until that is known. */
  remote: RemoteInfo | null | undefined
  change: (which: Which, opening?: Opening) => void
  /** Read once by the page the change was for, which then empties it. */
  opening: RefObject<Opening | null>
  /** The dialog on joining, sharing and people. */
  manage: () => void
  /** Move something to the team board; null while there is none to move it to. */
  share: ((what: ShareWhat) => void) | null
}

const BoardsContext = createContext<Boards | null>(null)

/** Null outside a pane (a chat card). */
export const useBoards = () => useContext(BoardsContext)

/** A host whose calls, events and panes stay on one board. */
function hostOn(host: Host, which: Which): Host {
  const { panels } = host
  return {
    ...host,
    iii: onBoard(host.iii, which),
    ...(panels
      ? {
          panels: {
            ...panels,
            open: (request) =>
              panels.open({ ...request, context: { board: which, ...(request.context as object | undefined) } }),
          },
        }
      : {}),
  }
}

const boardIn = (context: unknown): Which | null => {
  const board = (context as { board?: unknown } | null | undefined)?.board
  return board === 'team' || board === 'local' ? board : null
}

/** The invite that the link of one opened this page with: `#/worker/kanban/kanban-board?context={"join":"…"}`. */
const inviteIn = (context: unknown): string | null => {
  const invite = (context as { join?: unknown } | null | undefined)?.join
  return typeof invite === 'string' && invite.trim() ? invite.trim() : null
}

/** An invite is not to stay in the address bar and in what the browser remembers of this tab. */
function forgetInvite() {
  const { hash, pathname, search } = window.location
  if (hash.startsWith('#/worker/') && hash.includes('?'))
    window.history.replaceState(window.history.state, '', `${pathname}${search}${hash.split('?')[0]}`)
}

/** The team board of this machine. Read again when the worker says that it changed. */
function useTeamBoard(host: Host) {
  const [remote, setRemote] = useState<RemoteInfo | null>()
  const [file, setFile] = useState<string>()
  const [team, setTeam] = useState<string>()
  const [error, setError] = useState<string | null>(null)
  const [attempt, retry] = useState(0)
  useLayoutEffect(() => {
    let revision = 0
    const read = async () => {
      const request = ++revision
      setRemote(undefined)
      try {
        const info = await api.config(host.iii)
        if (request !== revision) return
        setError(null)
        setFile(info.board_file ?? '')
        setTeam(info.remote ? JSON.stringify([info.remote.server, info.remote.user]) : undefined)
        setRemote(info.remote ?? null)
      } catch (caught) {
        if (request !== revision) return
        setRemote(undefined)
        setError(errorMessage(caught))
      }
    }
    void read()
    const off = subscribeChanges(host.iii, (event) => {
      if (event?.event === CONFIG_EVENT) void read()
    })
    return () => {
      revision++
      setRemote(undefined)
      off()
    }
  }, [host, attempt])
  return { remote, file, team, error, retry: () => retry((n) => n + 1) }
}

/** Everything under it is on one board; the dialogs that go from one board to the other are here, over both. */
function OnBoard({
  host,
  which,
  remote,
  identity,
  change,
  invite,
  onInviteDone,
  children,
}: {
  host: Host
  which: Which
  identity?: string
  remote: RemoteInfo | null | undefined
  change: (which: Which) => void
  /** One to ask the person about. */
  invite?: string | null
  onInviteDone?: () => void
  children: (scoped: Host) => ReactNode
}) {
  const scoped = useMemo(() => hostOn(host, which), [host, which])
  const [managing, setManaging] = useState(false)
  const [sharing, setSharing] = useState<ShareWhat | null>(null)
  const opening = useRef<Opening | null>(null)
  const boards: Boards = {
    client: host.iii,
    identity,
    which,
    remote,
    opening,
    change: (next, what) => {
      opening.current = what ?? null
      change(next)
    },
    manage: () => setManaging(true),
    share: which === 'local' && remote?.connected ? setSharing : null,
  }
  return (
    <BoardsContext.Provider value={boards}>
      {/* Keep editors mounted, but do not read this board until its identity is known again. */}
      {remote === undefined ? <div aria-busy="true">Reading board settings…</div> : null}
      <Activity mode={remote === undefined ? 'hidden' : 'visible'}>{children(scoped)}</Activity>
      {managing && remote !== undefined ? <TeamDialog boards={boards} host={host} onOpenChange={setManaging} open /> : null}
      {invite && onInviteDone ? (
        <JoinDialog
          host={host}
          invite={invite}
          key={invite}
          onClose={onInviteDone}
          onJoined={() => {
            onInviteDone()
            change('team')
          }}
          remote={remote}
        />
      ) : null}
      <ShareDialog boards={boards} host={host} onClose={() => setSharing(null)} what={sharing} />
    </BoardsContext.Provider>
  )
}

/** The panel requests that already moved a pane: the host hands the last one to every mount. */
const followed = new Set<number>()

type PageProps = PageRenderProps & { host: Host }

/**
 * A page that shows one board at a time, the one this pane was on last. Changing it is a new page: nothing of the
 * other board (its project, filters, open ticket) carries over, and each board keeps its own.
 */
export function withBoards<P extends PageProps>(Page: ComponentType<P>) {
  return function PageOnABoard(props: P) {
    const { host, panelContext, paneId, tabId } = props
    const pane = paneId || tabId || 'default'
    const [stored, setStored] = usePaneState<Which>(`kanban:which:${pane}`, 'local')
    const { remote, file, team, error, retry } = useTeamBoard(host)
    const request = panelContext && !followed.has(panelContext.id) ? panelContext : null
    const asked = boardIn(request?.context)
    const [invite, setInvite] = useState<string | null>(null)
    // Applied in this render already: the page below acts on the request as soon as it is there.
    const wanted = asked ?? (stored === 'team' ? 'team' : 'local')
    const which: Which = wanted === 'team' && remote !== null ? 'team' : 'local'
    const identity = which === 'local' ? file : team
    useEffect(() => {
      if (!request) return
      followed.add(request.id)
      if (asked) setStored(asked)
      const sent = inviteIn(request.context)
      if (sent) {
        setInvite(sent)
        forgetInvite()
      }
    }, [request, asked, setStored])
    if (error) return <Notice title="Could not read the board settings" detail={error} actionLabel="Retry" onAction={retry} />
    if (file === undefined) return <div aria-busy="true">Reading board settings…</div>
    return (
      <OnBoard
        change={setStored}
        host={host}
        identity={identity}
        invite={invite}
        onInviteDone={() => setInvite(null)}
        remote={remote}
        which={which}
      >
        {(scoped) => <Page {...props} host={scoped} key={JSON.stringify([which, identity])} paneId={which === 'team' ? `${pane}:team` : paneId} />}
      </OnBoard>
    )
  }
}

/** The board of a ticket somebody may have named without saying where it is; null while that is asked. */
function useBoardOf(host: Host, id: string | null, told: Which | null): Which | null {
  const [found, setFound] = useState<{ id: string; which: Which } | null>(null)
  useEffect(() => {
    if (!id || told) return
    let cancelled = false
    const settle = (which: Which) => {
      if (!cancelled) setFound({ id, which })
    }
    void api
      .ticket(host.iii, id)
      .then((ticket) => settle(ticket.board === 'team' ? 'team' : 'local'))
      // The page asks again and says what is wrong.
      .catch(() => settle('local'))
    return () => {
      cancelled = true
    }
  }, [host, id, told])
  if (told || !id) return told ?? 'local'
  return found && found.id === id ? found.which : null
}

/** A pane with one ticket: on whichever board it is. `waiting` is drawn while that is asked. */
export function TicketOnItsBoard({
  host,
  id,
  context,
  onTicket,
  onBoardPage,
  waiting,
  children,
}: {
  host: Host
  id: string | null
  /** What the pane was opened with: it may say the board. */
  context: unknown
  /** Show another ticket here, by its key on the team board. */
  onTicket: (key: string) => void
  onBoardPage: (which: Which) => void
  waiting: ReactNode
  children: (scoped: Host) => ReactNode
}) {
  const { remote, file, team, error, retry } = useTeamBoard(host)
  const which = useBoardOf(host, id, boardIn(context))
  if (error) return <Notice title="Could not read the board settings" detail={error} actionLabel="Retry" onAction={retry} />
  if (!which || file === undefined) return waiting
  const identity = which === 'local' ? file : team
  return (
    <OnBoard change={onBoardPage} host={host} key={JSON.stringify([which, identity])} remote={remote} which={which}>
      {(scoped) => <TicketMoves onTicket={onTicket}>{children(scoped)}</TicketMoves>}
    </OnBoard>
  )
}

/** In a ticket's own pane, "open it there" is this pane on the moved ticket, not the board. */
function TicketMoves({ onTicket, children }: { onTicket: (key: string) => void; children: ReactNode }) {
  const boards = useBoards()
  if (!boards) return children
  const change: Boards['change'] = (which, opening) =>
    opening?.ticket ? onTicket(opening.ticket) : boards.change(which, opening)
  return <BoardsContext.Provider value={{ ...boards, change }}>{children}</BoardsContext.Provider>
}

/** The header's first word on a machine with two boards: which one this is, and the way to the other. */
export function BoardSwitcher() {
  const boards = useBoards()
  // Controlled: picking a board closes the menu, as in the project switcher beside it.
  const [open, setOpen] = useState(false)
  if (!boards?.remote) return null
  const { which, remote, change, manage } = boards
  const name = which === 'team' ? 'Team' : 'This machine'
  return (
    <ShadcnDropdownMenu onOpenChange={setOpen} open={open}>
      <ShadcnDropdownMenuTrigger
        render={
          <ShadcnButton
            aria-label={`Board: ${name}. Change board`}
            className="kb-hub-switcher kb-board-switcher"
            size="sm"
            type="button"
            variant="ghost"
          >
            <span className="kb-hub-switcher__name">{name}</span>
            <ChevronsUpDown className="kb-hub-switcher__chevron" size={16} />
          </ShadcnButton>
        }
      />
      <ShadcnDropdownMenuContent align="start" className="kb-menu kb-hub-switcher__menu">
        <ShadcnDropdownMenuRadioGroup
          onValueChange={(next: string) => {
            setOpen(false)
            change(next === 'team' ? 'team' : 'local')
          }}
          value={which}
        >
          <ShadcnDropdownMenuRadioItem className="kb-menu__row" value="local">
            <span className="kb-menu__label">This machine</span>
          </ShadcnDropdownMenuRadioItem>
          <ShadcnDropdownMenuRadioItem className="kb-menu__row" value="team">
            <span className="kb-menu__label">Team</span>
            <span className="kb-menu__hint">{remote.connected ? remote.host : 'not available'}</span>
          </ShadcnDropdownMenuRadioItem>
        </ShadcnDropdownMenuRadioGroup>
        <ShadcnDropdownMenuSeparator />
        <ShadcnDropdownMenuGroup>
          <ShadcnDropdownMenuItem className="kb-menu__row" onClick={manage}>
            <Users size={16} />
            People and invites…
          </ShadcnDropdownMenuItem>
        </ShadcnDropdownMenuGroup>
      </ShadcnDropdownMenuContent>
    </ShadcnDropdownMenu>
  )
}

/** Under the header, while the team's board cannot be used: why. */
export function TeamBoardBar() {
  const boards = useBoards()
  const remote = boards?.remote
  if (boards?.which !== 'team' || !remote || remote.connected) return null
  return (
    <div className="kb-team" data-down={remote.error ? 'true' : undefined} role="status">
      <StatusDot tone="alert" />
      <span className="kb-team__text">
        {remote.error
          ? `The team board is not available: ${remote.error}`
          : `Connecting to the team board on ${remote.host}…`}
      </span>
      {remote.code ? (
        <ShadcnButton onClick={boards.manage} size="xs" type="button" variant="outline">
          What to do
        </ShadcnButton>
      ) : null}
    </div>
  )
}
