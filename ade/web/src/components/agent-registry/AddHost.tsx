import { useAgentSignIns } from '@/components/chat/agent-sign-ins'
import { getDefaultBackend } from '@/lib/backend'
import { probeAcpAgent } from '@/lib/backend/acp-sign-in'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { refreshHarnessCatalog } from '@/lib/harnesses'
import { AddDialog } from './AddDialog'
import { useInstalledAgents } from './use-installed-agents'

/**
 * The one dialog for everything one can add, for whoever asks: the model
 * picker's +, the Providers dialog, ⌘K. Settings opens the same one itself.
 * A sign-in begun from it goes on once it is closed.
 */
export function AddHost({
  open,
  onClose,
}: {
  open: boolean
  onClose: () => void
}) {
  const { signIn, dialogs } = useAgentSignIns((agent, done) => {
    void refreshHarnessCatalog(true)
    // Not done: the worker probes the agent now, and the read above may come
    // first. The probe call waits for that one.
    if (!done)
      probeAcpAgent(agent).then(
        () => refreshHarnessCatalog(true),
        () => {},
      )
  })
  return (
    <>
      {open ? <OpenDialog onClose={onClose} onSignIn={signIn} /> : null}
      {dialogs}
    </>
  )
}

function OpenDialog({
  onClose,
  onSignIn,
}: {
  onClose: () => void
  onSignIn: (agent: string, name: string) => void
}) {
  const caps = useChatCapabilities(getDefaultBackend().id === 'real')
  const store = useInstalledAgents(caps.agentRegistry)
  return (
    <AddDialog
      store={store}
      start={null}
      onUsed={async () => {
        void refreshHarnessCatalog(true)
        await store.reload()
      }}
      onSignIn={(row) => {
        onClose()
        onSignIn(row.agent, row.name)
      }}
      onClose={onClose}
    />
  )
}
