import { type Dispatch, useEffect, useRef, useState } from 'react'
import {
  bringBackTerminals,
  canComeBack,
  type ChatRef,
  listTerminals,
  releaseTerminal,
  type ReturnedTerminal,
  terminalsOfChat,
  terminalUi,
} from './chat-terminals'
import {
  MAX_TERMINAL_SESSIONS,
  returnedPaneId,
  type TerminalWorkspaceAction,
  type TerminalWorkspaceState,
} from './terminal-layout'
import {
  loadRecoverableTerminalLeases,
  removeRecoverableTerminalLease,
  saveRecoverableTerminalLease,
} from './terminal-leases'
import {
  type TerminalOutputRouter,
  terminalOutputRouterHost,
} from './terminal-output-router'

interface ChatTerminalsOptions {
  /** The terminal dock is open and the page knows its folder. */
  open: boolean
  chatRef: ChatRef
  workspace: TerminalWorkspaceState
  dispatch: Dispatch<TerminalWorkspaceAction>
  /** Panes somebody asked for (a folder, a command): never given up for others. */
  askedFor: ReadonlySet<string>
  router: TerminalOutputRouter | null
  leaseStore: Storage | null
  storageKey: string
}

/**
 * When the dock opens with no terminals of its own, brings back the chat's
 * terminals that no pane shows. Terminals this pane holds that lost their place
 * in the layout (a reload before it was saved) get one again in any case.
 * Returns whether the panes may connect: until the worker has answered, the
 * layout's empty pane must not start a shell that the returning terminals then
 * replace.
 */
export function useChatTerminals(options: ChatTerminalsOptions): boolean {
  const [settled, setSettled] = useState(false)
  const latest = useRef(options)
  latest.current = options
  const askingRef = useRef(false)
  const mountedRef = useRef(true)

  useEffect(() => {
    mountedRef.current = true
    return () => {
      mountedRef.current = false
    }
  }, [])

  const { open } = options
  useEffect(() => {
    // One question at a time, across React's strict effect replay too: the
    // second would find the first one's terminals already attached.
    if (!open || askingRef.current) return
    const { askedFor, chatRef, leaseStore, router, storageKey, workspace } =
      latest.current
    const panes = Object.keys(workspace.panes)
    const leases = loadRecoverableTerminalLeases(leaseStore, storageKey)
    const leftovers = leases.filter((lease) => !panes.includes(lease.paneId))
    // Once connected, every pane in the layout is a terminal. Before that, a
    // pane without a lease only stands for the shell it would start.
    const hasOwn = settled
      ? panes.length > 0
      : leases.length > leftovers.length
    const chat = chatRef.current
    if (!chat || !router || (hasOwn && leftovers.length === 0)) {
      setSettled(true)
      return
    }
    const standIns = hasOwn
      ? []
      : panes.filter((paneId) => !askedFor.has(paneId))
    const host = terminalOutputRouterHost(router)

    const forget = (paneId: string, reconnectToken: string) => {
      const held = loadRecoverableTerminalLeases(leaseStore, storageKey).find(
        (lease) => lease.paneId === paneId,
      )
      if (held?.reconnectToken !== reconnectToken) return
      try {
        removeRecoverableTerminalLease(
          leaseStore,
          storageKey,
          paneId,
          reconnectToken,
        )
      } catch {
        // It stays in storage, and is looked at again next time.
      }
    }
    // Taken back, and in no pane yet.
    const waiting = new Map<string, ReturnedTerminal>()
    const take = (terminal: ReturnedTerminal) => {
      waiting.set(terminal.sessionId, terminal)
      try {
        saveRecoverableTerminalLease(leaseStore, storageKey, {
          paneId: returnedPaneId(terminal.sessionId),
          sessionId: terminal.sessionId,
          reconnectToken: terminal.reconnectToken,
          lastSequence: 0,
        })
      } catch {
        // Storage is full or blocked: the lease in memory serves this page.
      }
    }
    const giveBack = (terminal: ReturnedTerminal) => {
      forget(returnedPaneId(terminal.sessionId), terminal.reconnectToken)
      releaseTerminal(host, terminal)
    }
    // A window that closes keeps the leases: after a reload they are leftovers.
    const letGo = () => {
      for (const terminal of waiting.values()) releaseTerminal(host, terminal)
    }

    const bringBack = async () => {
      const sessions = await listTerminals(host)
      const held = leftovers.flatMap((lease) => {
        const session = sessions.find((s) => s.session_id === lease.sessionId)
        if (session) return [{ paneId: lease.paneId, session }]
        forget(lease.paneId, lease.reconnectToken)
        return []
      })
      const hidden = hasOwn
        ? []
        : terminalsOfChat(sessions, chat, terminalUi(router.outputFunctionId))
            .filter(canComeBack)
            .filter((session) => !held.some((lost) => lost.session === session))
      await bringBackTerminals(host, router.outputFunctionId, hidden, take)
      // The page can be gone by now.
      if (!mountedRef.current) {
        for (const terminal of waiting.values()) giveBack(terminal)
        return
      }
      const taken = hidden.flatMap(
        ({ session_id }) => waiting.get(session_id) ?? [],
      )
      // Or have opened more terminals: what finds no place is let go of.
      const kept = Object.keys(latest.current.workspace.panes).filter(
        (paneId) => !standIns.includes(paneId),
      )
      const room = Math.max(0, MAX_TERMINAL_SESSIONS - kept.length - held.length)
      for (const terminal of taken.slice(room)) giveBack(terminal)
      const terminals = [
        ...held.map(({ paneId, session }) => ({ paneId, cwd: session.cwd })),
        ...taken.slice(0, room).map(({ sessionId, cwd }) => ({
          paneId: returnedPaneId(sessionId),
          cwd,
        })),
      ]
      if (terminals.length === 0) return
      latest.current.dispatch({ type: 'terminals-returned', terminals, standIns })
    }

    askingRef.current = true
    window.addEventListener('pagehide', letGo)
    void bringBack()
      // The worker cannot say: the panes open new terminals, as they always did.
      .catch(() => undefined)
      .finally(() => {
        window.removeEventListener('pagehide', letGo)
        askingRef.current = false
        if (mountedRef.current) setSettled(true)
      })
  }, [open])

  return settled
}
