import {
  Button,
  DirectoryPicker,
  type Host,
  PageHeader,
  PageShell,
  type PageRenderProps,
} from '@iii-dev/console-ui'
import { SquareTerminal } from '@iii-workers/icons'
import { useEffect, useMemo, useReducer, useRef, useState } from 'react'
import { paneStateKey } from './pane-scope'
import { TerminalWorkspace, type TerminalWorkspaceHandle } from './TerminalWorkspace'
import { openFileInIde } from './terminal-files'
import { TERMINAL_KEYS } from './terminal-keys'
import {
  loadTerminalLayout,
  reduceTerminalWorkspace,
  saveTerminalLayout,
  terminalPageKeys,
} from './terminal-layout'
import {
  loadRecoverableTerminalLeases,
  preferStoredLeases,
  removeRecoverableTerminalLease,
} from './terminal-leases'
import type { TerminalOutputRouter } from './terminal-output-router'
import { useTerminalFolder, useTerminalPlace } from './terminal-page-state'
import type { TerminalConnectionCoordinator } from './terminal-session-state'
import { mayTakeFocus, terminalOpenedByHand } from './terminal-view'
import { useChatTerminals } from './use-chat-terminals'

/** Below this, side-by-side splits stack, as on a narrow IDE page. */
const STACK_BELOW_PX = 520

type TerminalPageProps = PageRenderProps & {
  host: Host
  router: TerminalOutputRouter
}

/**
 * A chat's terminals and nothing else: what the button in the chat's header
 * opens (`PageRegistration.chatButton`). The terminals are the chat's, the same
 * ones the IDE page's dock offers it: one on screen in a pane there stays there.
 */
export function TerminalPage(props: TerminalPageProps) {
  const { conversationId, tabId, paneId } = props
  const owner = conversationId ?? paneStateKey(tabId, paneId)
  // A page every chat shares moves between them, and nothing it knows of one
  // chat (its folder, its terminals) may reach the next.
  return <ChatTerminalPage key={owner} {...props} owner={owner} />
}

function ChatTerminalPage(props: TerminalPageProps & { owner: string }) {
  const { host, router, conversationId, workingDir, panelContext, owner } = props
  const keys = terminalPageKeys(owner)
  const chat = conversationId ?? null
  const [picked, setPicked] = useState<string | null>(null)
  const chosen = workingDir ?? picked
  const {
    place,
    movable,
    showHere,
    folder: running,
  } = useTerminalPlace({
    host,
    router,
    chat,
    // On a page every chat shares the last event may be another chat's. An older
    // console doesn't say whose it is.
    event: panelContext && (panelContext.conversationId ?? chat) === chat ? panelContext.id : null,
    held: () => new Set(savedLeases(keys.leases).map((lease) => lease.sessionId)),
    startOver: () => forgetTerminals(keys),
  })
  // Terminals can run in a chat that has no folder: they come before the question.
  const folder = chosen ?? running ?? null
  const { path, error, retry } = useTerminalFolder(host, folder)
  // A folder that is gone takes no terminal with it: those that run are shown.
  const root = path ?? (error === null ? null : folder)

  return (
    <PageShell>
      <PageHeader
        icon={<SquareTerminal />}
        title="Terminal"
        description={root ?? undefined}
        onClose={props.onRequestClose}
      />
      {place === 'waiting' || place === 'none' || place === 'silent' ? (
        <Waiting
          place={place}
          movable={movable}
          onShowHere={showHere}
        />
      ) : place === 'asking' || (chosen === null && running === undefined) ? null : folder === null ? (
        <div className="shui-terminal-notice">
          <p>This chat has no folder yet. The terminal opens in the one you pick.</p>
          <DirectoryPicker
            value={null}
            triggerAppearance="chip"
            emptyLabel="Pick a folder"
            onChange={(next) => {
              terminalOpenedByHand()
              setPicked(next)
              // The chat goes there too, where it can still move.
              if (conversationId) {
                host.chat?.requestWorkingDirectoryChange?.({ sessionId: conversationId, path: next })
              }
            }}
          />
        </div>
      ) : root === null ? null : (
        <>
          {error !== null ? (
            <div className="shui-terminal-folder-gone" role="alert">
              <span>
                {path === null
                  ? `New terminals can't open in this folder: ${error}`
                  : `${folder} can't be opened, so new terminals start in ${path}: ${error}`}
              </span>
              <Button size="sm" variant="secondary" onClick={retry}>
                Try again
              </Button>
            </div>
          ) : null}
          <Terminals {...props} root={root} />
        </>
      )}
    </PageShell>
  )
}

/** This window did not open the terminal, and would take it from another one. */
function Waiting({
  place,
  movable,
  onShowHere,
}: {
  place: 'waiting' | 'none' | 'silent'
  movable: boolean
  onShowHere: () => void
}) {
  return (
    <div className="shui-terminal-notice">
      <p>
        {place === 'none'
          ? 'No terminal is running in this chat.'
          : place === 'silent'
            ? "The IDE worker doesn't answer."
            : movable
              ? "This chat's terminal is running, but not shown in this window."
              : "This chat's terminal is open in the IDE or on another device."}
      </p>
      <Button variant="secondary" onClick={onShowHere} data-autofocus="">
        {place === 'silent' ? 'Try again' : movable ? 'Show it here' : 'New terminal'}
      </Button>
    </div>
  )
}

function savedLeases(storageKey: string) {
  return loadRecoverableTerminalLeases(terminalStore(), storageKey)
}

/** Terminals that can't be moved stay where they are. What is left of them in
    this browser would only come up as a dead pane. */
function forgetTerminals(keys: ReturnType<typeof terminalPageKeys>): void {
  const store = terminalStore()
  try {
    for (const { paneId, reconnectToken } of savedLeases(keys.leases)) {
      removeRecoverableTerminalLease(store, keys.leases, paneId, reconnectToken)
    }
    store?.removeItem(keys.layout)
  } catch {
    // They stay, and their panes say that they are open elsewhere.
  }
}

function terminalStore(): Storage | null {
  try {
    return window.localStorage
  } catch {
    return null
  }
}

function Terminals({
  host,
  owner,
  root,
  router,
  // An older console doesn't say, and draws a page only while it is on screen.
  visible = true,
  conversationId,
  onRequestClose,
  commands,
}: TerminalPageProps & { owner: string; root: string }) {
  const keys = terminalPageKeys(owner)
  const store = useMemo(() => {
    const storage = terminalStore()
    preferStoredLeases(storage, keys.leases)
    return storage
  }, [keys.leases])
  // Attached from the first time it is on screen: behind another tab of its pane
  // the terminals keep their place, their scroll and their mark.
  const [shown, setShown] = useState(visible)
  if (visible && !shown) setShown(true)
  const [state, dispatch] = useReducer(reduceTerminalWorkspace, null, () =>
    loadTerminalLayout(store, keys.layout, root),
  )
  useEffect(() => saveTerminalLayout(store, keys.layout, state), [store, keys.layout, state])

  const chatRef = useRef(conversationId)
  chatRef.current = conversationId
  const ready = useChatTerminals({
    open: shown,
    chatRef,
    workspace: state,
    dispatch,
    askedFor: NOTHING_ASKED_FOR,
    router,
    leaseStore: store,
    storageKey: keys.leases,
  })

  // The last terminal closed by hand takes the page with it, as in T3 Code and
  // VS Code; opening the page again starts a new one.
  const closeRef = useRef(onRequestClose)
  closeRef.current = onRequestClose
  const empty = state.tabs.length === 0
  useEffect(() => {
    if (empty) closeRef.current?.()
  }, [empty])

  useEffect(
    () =>
      commands?.register([
        {
          id: 'close',
          title: 'Hide the terminal',
          detail: 'Its programs keep running',
          keywords: ['close', 'toggle'],
          shortcut: TERMINAL_KEYS.toggle,
          firesWhileTyping: true,
          run: () => closeRef.current?.(),
        },
      ]),
    [commands],
  )

  const openFile = useMemo(() => openFileInIde(host, conversationId), [host, conversationId])
  const coordinators = useRef(new Map<string, TerminalConnectionCoordinator>()).current
  const [frame, setFrame] = useState<HTMLDivElement | null>(null)
  const [narrow, setNarrow] = useState(false)
  const workspaceRef = useRef<TerminalWorkspaceHandle>(null)
  useEffect(() => {
    if (!frame) return
    const observer = new ResizeObserver(([entry]) => {
      // A hidden page measures zero: that says nothing about its layout.
      if (entry && entry.contentRect.width > 0) setNarrow(entry.contentRect.width < STACK_BELOW_PX)
    })
    observer.observe(frame)
    return () => observer.disconnect()
  }, [frame])

  return (
    <div
      ref={setFrame}
      className="shui-terminal-page"
      // The console hands the keyboard to the page it opens; it goes on to the
      // terminal, unless the page only came back with a reload.
      data-autofocus=""
      tabIndex={-1}
      onFocus={(event) => {
        if (event.target === event.currentTarget && mayTakeFocus(event.currentTarget)) workspaceRef.current?.focus()
      }}
    >
      <TerminalWorkspace
        ref={workspaceRef}
        state={state}
        dispatch={dispatch}
        root={root}
        visible={ready}
        hidden={!visible}
        narrow={narrow}
        router={router}
        leaseStore={store}
        storageKey={keys.leases}
        connectionCoordinators={coordinators}
        chatRef={chatRef}
        openFile={openFile}
        commands={commands}
      />
    </div>
  )
}

const NOTHING_ASKED_FOR: ReadonlySet<string> = new Set()
