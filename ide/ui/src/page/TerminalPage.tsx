import {
  DirectoryPicker,
  EmptyState,
  type Host,
  PageHeader,
  PageShell,
  type PageRenderProps,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { SquareTerminal } from '@iii-workers/icons'
import { useEffect, useMemo, useReducer, useRef, useState } from 'react'
import { workspaceValidate } from './coder'
import { paneStateKey } from './pane-scope'
import { TerminalWorkspace, type TerminalWorkspaceHandle } from './TerminalWorkspace'
import { TERMINAL_KEYS } from './terminal-keys'
import {
  loadTerminalLayout,
  reduceTerminalWorkspace,
  saveTerminalLayout,
  terminalPageKeys,
} from './terminal-layout'
import type { TerminalOutputRouter } from './terminal-output-router'
import type { TerminalConnectionCoordinator } from './terminal-session-state'
import { mayTakeFocus } from './terminal-view'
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
  const { conversationId, workingDir, tabId, paneId } = props
  const owner = conversationId ?? paneStateKey(tabId, paneId)
  const [picked, setPicked] = useState<string | null>(null)
  const folder = workingDir ?? picked
  const root = useFolder(props.host, folder)

  return (
    <PageShell>
      <PageHeader
        icon={<SquareTerminal />}
        title="Terminal"
        description={root.path ?? undefined}
        onClose={props.onRequestClose}
      />
      {folder === null ? (
        <div className="shui-terminal-folder">
          <p>This chat has no folder yet. The terminal opens in the one you pick.</p>
          <DirectoryPicker
            value={null}
            triggerAppearance="chip"
            emptyLabel="Pick a folder"
            onChange={(path) => {
              setPicked(path)
              // The chat goes there too, where it can still move.
              if (conversationId) {
                props.host.chat?.requestWorkingDirectoryChange?.({ sessionId: conversationId, path })
              }
            }}
          />
        </div>
      ) : root.error !== null ? (
        <EmptyState icon={SquareTerminal} title="This folder can't be opened" description={root.error} />
      ) : root.path !== null ? (
        // Another chat, another set of terminals: a page every chat shares
        // moves between them.
        <Terminals key={owner} {...props} owner={owner} root={root.path} />
      ) : null}
    </PageShell>
  )
}

/** The folder as the worker names it, once it says it can be opened. */
function useFolder(host: Host, folder: string | null): { path: string | null; error: string | null } {
  const [checked, setChecked] = useState<{ folder: string; path: string | null; error: string | null } | null>(null)
  useEffect(() => {
    if (folder === null) return
    let cancelled = false
    workspaceValidate(host, folder).then(
      ({ path }) => {
        if (!cancelled) setChecked({ folder, path, error: null })
      },
      (error: unknown) => {
        if (!cancelled) setChecked({ folder, path: null, error: errorMessage(error) })
      },
    )
    return () => {
      cancelled = true
    }
  }, [host, folder])
  if (folder === null || checked === null) return { path: null, error: null }
  // While another folder is checked the terminals stay: only new ones open there.
  if (checked.folder !== folder) return { path: checked.path, error: null }
  return { path: checked.path, error: checked.error }
}

function Terminals({
  owner,
  root,
  router,
  visible,
  conversationId,
  onRequestClose,
  commands,
}: TerminalPageProps & { owner: string; root: string }) {
  const keys = terminalPageKeys(owner)
  const store = useMemo(() => {
    try {
      return window.localStorage
    } catch {
      return null
    }
  }, [])
  const [state, dispatch] = useReducer(reduceTerminalWorkspace, null, () =>
    loadTerminalLayout(store, keys.layout, root),
  )
  useEffect(() => saveTerminalLayout(store, keys.layout, state), [store, keys.layout, state])

  const chatRef = useRef(conversationId)
  chatRef.current = conversationId
  const ready = useChatTerminals({
    open: visible,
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
        visible={visible && ready}
        narrow={narrow}
        router={router}
        leaseStore={store}
        storageKey={keys.leases}
        connectionCoordinators={coordinators}
        chatRef={chatRef}
        commands={commands}
      />
    </div>
  )
}

const NOTHING_ASKED_FOR: ReadonlySet<string> = new Set()
