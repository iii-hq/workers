import { type ReactNode, useEffect, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Dialog } from '@/components/shadcn/dialog'
import { FormDialogContent, FormDialogTitle } from '@/components/ui/FormDialog'
import * as W from '@/lib/agent-registry-words'
import { getDefaultBackend } from '@/lib/backend'
import type {
  InstalledAgent,
  InstalledVersion,
} from '@/lib/backend/acp-registry'
import { type AcpAgentRow, listAcpAgents } from '@/lib/backend/acp-sign-in'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { DEFAULT_HARNESS_ID, useHarnessCatalog } from '@/lib/harnesses'
import { requestModelLibrary } from '@/lib/model-library/open'
import { AddStep, type Waiting } from './AddStep'
import { AgentPage, type Opened } from './AgentPage'
import { InstallView } from './InstallView'
import { Actions, Scrolled } from './parts'
import { UseView } from './UseView'
import type { InstalledAgentsStore } from './use-installed-agents'
import { useRegistrySearch } from './use-registry-search'

interface Props {
  store: InstalledAgentsStore
  /** One agent instead of the list: its update, its install, its new version. */
  start: Opened | null
  /** Chats use another version now. */
  onUsed: () => Promise<void>
  onSignIn: (row: AcpAgentRow) => void
  onClose: () => void
}

/**
 * T3 Code's one dialog for everything one can add: what waits on this
 * computer, agents and model providers. An agent of the registry then has a
 * page about it, its install, and the yes to use it in chats. Closing it
 * stops nothing: the install goes on, and its row in Settings opens it again.
 * Mounted while it is open, so it always starts anew.
 */
export function AddDialog(props: Props) {
  return (
    <Dialog open onOpenChange={(open) => !open && props.onClose()}>
      <FormDialogContent className="flex max-h-[min(44rem,calc(100dvh-2rem))] flex-col overflow-hidden [--dialog-max-width:38rem]">
        <Views {...props} />
      </FormDialogContent>
    </Dialog>
  )
}

/** The harnesses this computer has that can't run a chat yet. */
function useWaiting(active: boolean): Waiting[] {
  const caps = useChatCapabilities(getDefaultBackend().id === 'real')
  const catalog = useHarnessCatalog(active && caps.harnesses)
  const [agents, setAgents] = useState<AcpAgentRow[]>([])
  const asks = active && caps.agentSignIn
  useEffect(() => {
    if (!asks) return
    let over = false
    listAcpAgents().then(
      (rows) => !over && setAgents(rows),
      () => {},
    )
    return () => {
      over = true
    }
  }, [asks])
  if (!active || !caps.harnesses) return []
  return catalog.harnesses
    .map((harness) => ({
      harness,
      agent: agents.find((agent) => agent.harness === harness.id),
    }))
    .filter(
      ({ harness, agent }) =>
        harness.id !== DEFAULT_HARNESS_ID &&
        (harness.state !== 'ready' || agent?.canSignIn),
    )
}

function Views({ store, start, onUsed, onSignIn, onClose }: Props) {
  const caps = useChatCapabilities(getDefaultBackend().id === 'real')
  const search = useRegistrySearch(start === null && caps.agentRegistry)
  const waiting = useWaiting(start === null && caps.agentRegistry)
  const { list } = search
  const { again } = store
  // The worker knows the list now, and with it the new versions.
  useEffect(() => {
    if (list) again()
  }, [list, again])
  const [opened, setOpened] = useState(start)
  /** The version the person said yes to: reads after that change the lists. */
  const [taken, setTaken] = useState<{
    agent: InstalledAgent
    version: InstalledVersion
  } | null>(null)

  if (!opened) {
    return (
      <View title={W.add(caps.agentRegistry)}>
        <AddStep
          search={search}
          agents={caps.agentRegistry}
          waiting={waiting}
          store={store}
          onOpen={setOpened}
          onSignIn={onSignIn}
          onConfigureProvider={(providerId) => {
            onClose()
            requestModelLibrary({ view: 'provider', providerId })
          }}
          onProviders={() => {
            onClose()
            requestModelLibrary()
          }}
        />
      </View>
    )
  }
  const { id, name, view } = opened
  if (view === 'page') {
    return (
      <View
        title={
          opened.again
            ? `Install ${name} again`
            : `${opened.now ? 'Update' : 'Add'} ${name}`
        }
      >
        <AgentPage
          opened={opened}
          onInstall={(install) => {
            store.put(install)
            setOpened({ ...opened, view: 'install' })
          }}
          onBack={start ? undefined : () => setOpened(null)}
        />
      </View>
    )
  }
  const install = store.installs[id]
  const agent = store.agents.find((agent) => agent.id === id)
  const waits =
    agent?.next && (view === 'use' || !install || install.step === 'done')
      ? { agent, version: agent.next }
      : null
  const using = taken ?? waits
  if (using) {
    const { agent, version } = using
    return (
      <View title={`${version.name} ${version.version}`}>
        <UseView
          key={version.fingerprint}
          agent={agent}
          version={version}
          onTake={() => setTaken(using)}
          onUsed={async () => {
            store.drop(id)
            await onUsed()
          }}
          onSignIn={onSignIn}
          onClose={onClose}
        />
      </View>
    )
  }
  if (install && install.step !== 'done') {
    const failed = install.step === 'failed'
    const now = agent?.now?.version ?? null
    const again = install.version === now
    return (
      <View title={failed ? W.notInstalled(name, again) : `Installing ${name}`}>
        <InstallView
          key={install.fingerprint}
          install={install}
          now={now}
          onChange={store.put}
          onStopped={() => store.drop(id)}
          onAgain={() => {
            store.dismiss(install)
            setOpened({ ...opened, now, again, view: 'page' })
          }}
          onClose={onClose}
        />
      </View>
    )
  }
  // Another window went on with it: nothing is asked or begun by itself.
  return (
    <View title={name}>
      <Scrolled label={name}>
        <p role="status" className="text-pretty text-sm text-ink">
          {W.gone(name)}
        </p>
      </Scrolled>
      <Actions>
        <Button type="button" onClick={onClose}>
          Close
        </Button>
      </Actions>
    </View>
  )
}

function View({ title, children }: { title: string; children: ReactNode }) {
  return (
    <>
      <div className="pt-5 pr-12 pb-4 pl-5">
        <FormDialogTitle>{title}</FormDialogTitle>
      </div>
      {children}
    </>
  )
}
