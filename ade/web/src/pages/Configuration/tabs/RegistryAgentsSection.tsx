import { Ellipsis } from '@iii-workers/icons'
import { useState } from 'react'
import { AddDialog } from '@/components/agent-registry/AddDialog'
import type { Opened } from '@/components/agent-registry/AgentPage'
import { AgentUpdates } from '@/components/agent-registry/AgentUpdates'
import {
  isRunning,
  useInstalledAgents,
} from '@/components/agent-registry/use-installed-agents'
import { HarnessMark } from '@/components/chat/HarnessMark'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { useConfirm } from '@/components/ui/ConfirmDialog'
import * as W from '@/lib/agent-registry-words'
import {
  goBackTo,
  type Install,
  type InstalledAgent,
  removeAgent,
  setAgentUpdates,
} from '@/lib/backend/acp-registry'
import type { AcpAgentRow } from '@/lib/backend/acp-sign-in'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { errText } from '@/lib/errors'
import { conversationHarnessId } from '@/lib/harnesses'
import {
  SettingsList,
  SettingsRow,
  SettingsSection,
} from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

/**
 * Settings › Agents from the registry: adds one, and updates, takes back and
 * removes those iii installed. They run chats like the harnesses above.
 */
export function RegistryAgentsSection({
  onChanged,
  onSignIn,
}: {
  /** The list of harnesses is another one now. */
  onChanged: () => void
  onSignIn: (row: AcpAgentRow) => void
}) {
  const store = useInstalledAgents(true)
  const chats = useConversationsCtxOptional()?.conversations ?? []
  const [open, setOpen] = useState<{ start: Opened | null } | null>(null)
  const [busy, setBusy] = useState<Record<string, boolean>>({})
  const [errors, setErrors] = useState<Record<string, string | undefined>>({})
  /** What the last removal said to know. */
  const [removed, setRemoved] = useState<{
    id: string
    name: string
    note: string
  } | null>(null)
  const { confirm, dialog } = useConfirm()

  const changed = async () => {
    onChanged()
    await store.reload()
  }
  const change = async (id: string, work: () => Promise<void>) => {
    setBusy((all) => ({ ...all, [id]: true }))
    setErrors((all) => ({ ...all, [id]: undefined }))
    try {
      await work()
    } catch (failure) {
      setErrors((all) => ({ ...all, [id]: errText(failure) }))
    } finally {
      // Also after an error: the answer can have been lost on its way.
      await changed().catch(() => {})
      setBusy((all) => ({ ...all, [id]: false }))
    }
  }
  const remove = async (agent: InstalledAgent, name: string) => {
    const harness = `acp-${agent.agent}`
    const used = chats.filter((c) => conversationHarnessId(c) === harness)
    const yes = await confirm({
      title: W.removeTitle(name),
      description: W.removeBody(name, used.length),
      confirmLabel: 'Remove',
      cancelLabel: 'Keep it',
      tone: 'danger',
    })
    if (!yes) return
    await change(agent.id, async () => {
      const note = await removeAgent(agent.id)
      setRemoved(note ? { id: agent.id, name, note } : null)
      store.drop(agent.id)
    })
  }

  // Not once it is installed again.
  const left = store.agents.some((agent) => agent.id === removed?.id)
    ? null
    : removed
  // A first install has no agent yet.
  const alone = Object.values(store.installs).filter(
    ({ id }) => !store.agents.some((agent) => agent.id === id),
  )
  const show = (start: Opened | null) => setOpen({ start })
  return (
    <SettingsSection
      id={GENERAL_ANCHOR.registryAgents}
      title={W.SECTION}
      description={W.SECTION_ABOUT}
    >
      <SettingsList>
        {store.agents.map((agent) => (
          <AgentRow
            key={agent.id}
            agent={agent}
            install={store.installs[agent.id]}
            busy={busy[agent.id] === true}
            error={errors[agent.id]}
            onOpen={show}
            onUpdates={(fingerprint, enabled) =>
              void change(agent.id, () =>
                setAgentUpdates(agent.id, fingerprint, enabled),
              )
            }
            onBack={(fingerprint) =>
              void change(agent.id, () => goBackTo(agent.id, fingerprint))
            }
            onRemove={(name) => void remove(agent, name)}
            onDismiss={store.dismiss}
          />
        ))}
        {alone.map((install) => (
          <InstallRow
            key={install.id}
            install={install}
            onOpen={() =>
              show({
                id: install.id,
                name: install.name,
                npm: install.npm,
                now: null,
                view: 'install',
              })
            }
            onDismiss={() => store.dismiss(install)}
          />
        ))}
        {left ? (
          <SettingsRow
            label={W.removed(left.name)}
            description={<span role="status">{left.note}</span>}
          />
        ) : null}
        {store.problem ? (
          <SettingsRow
            label={W.UNREAD}
            description={<span role="alert">{store.problem.text}</span>}
            action={
              <Button type="button" variant="outline" onClick={store.again}>
                Try again
              </Button>
            }
          />
        ) : null}
        <SettingsRow
          label="Another agent"
          description="Search the registry by name, or look through all of it."
          action={
            <Button type="button" variant="outline" onClick={() => show(null)}>
              {W.ADD_AGENT}
            </Button>
          }
        />
      </SettingsList>
      {dialog}
      {open ? (
        <AddDialog
          store={store}
          start={open.start}
          onUsed={changed}
          onSignIn={(row) => {
            setOpen(null)
            onSignIn(row)
          }}
          onClose={() => setOpen(null)}
        />
      ) : null}
    </SettingsSection>
  )
}

function InstallRow({
  install,
  onOpen,
  onDismiss,
}: {
  install: Install
  onOpen: () => void
  onDismiss: () => void
}) {
  const failed = install.step === 'failed'
  return (
    <SettingsRow
      data-registry-agent={install.id}
      label={<Name id={install.id} name={install.name} />}
      description={
        <span className={failed ? 'text-alert' : undefined}>
          {W.stands(install, null)}
        </span>
      }
      control={
        <Button
          type="button"
          variant="outline"
          aria-label={`Show the install of ${install.name}`}
          onClick={onOpen}
        >
          Show
        </Button>
      }
      action={
        failed ? (
          <Button
            type="button"
            variant="quiet"
            aria-label={`Dismiss the failed install of ${install.name}`}
            onClick={onDismiss}
          >
            Dismiss
          </Button>
        ) : undefined
      }
    />
  )
}

function AgentRow({
  agent,
  install,
  busy,
  error,
  onOpen,
  onUpdates,
  onBack,
  onRemove,
  onDismiss,
}: {
  agent: InstalledAgent
  install: Install | undefined
  busy: boolean
  error: string | undefined
  onOpen: (opened: Opened) => void
  onUpdates: (fingerprint: string, enabled: boolean) => void
  onBack: (fingerprint: string) => void
  onRemove: (name: string) => void
  onDismiss: (install: Install) => void
}) {
  const { id, now, before, next, listed } = agent
  const name = (now ?? next ?? before)?.name || id
  const opened = { id, name, npm: agent.npm, now: now?.version ?? null }
  const moves = install && install.step !== 'done'
  // An update or the version that waits mends it as well.
  const broken = agent.changed && !moves && !next
  const again = () => onOpen({ ...opened, view: 'page', again: true })
  const text = moves
    ? `${W.stands(install, opened.now)}${agent.changed && install.step === 'failed' ? ` ${W.CHANGED}` : ''}`
    : next
      ? now
        ? W.waits(next.version, now.version, agent.changed)
        : W.WAITS_FOR_YES
      : broken
        ? W.CHANGED
        : null
  return (
    <SettingsRow
      data-registry-agent={id}
      label={
        <Name
          id={id}
          name={name}
          version={
            now && listed && !next
              ? `${now.version} → ${listed}`
              : (now ?? next)?.version
          }
        />
      }
      description={
        <>
          {text ? (
            <span
              className={
                broken || install?.step === 'failed' ? 'text-alert' : undefined
              }
            >
              {text}
            </span>
          ) : (
            now?.address
          )}
          {now && agent.updateByItself !== null ? (
            <AgentUpdates
              name={name}
              version={now}
              enabled={agent.updateByItself}
              note={agent.updateNote}
              busy={busy}
              onChange={(enabled) => onUpdates(now.fingerprint, enabled)}
            />
          ) : null}
          {error ? (
            <span role="alert" className="block text-alert">
              {error}
            </span>
          ) : null}
        </>
      }
      control={
        moves ? (
          <Button
            type="button"
            variant="outline"
            aria-label={`Show the install of ${name}`}
            onClick={() => onOpen({ ...opened, view: 'install' })}
          >
            Show
          </Button>
        ) : next ? (
          <Button
            type="button"
            variant="outline"
            disabled={busy}
            aria-label={`${W.takeLabel(next.version, now?.version ?? null)}: ${name}`}
            onClick={() => onOpen({ ...opened, view: 'use' })}
          >
            {W.takeLabel(next.version, now?.version ?? null)}
          </Button>
        ) : listed ? (
          <Button
            type="button"
            variant="outline"
            aria-label={`Update ${name}`}
            disabled={busy}
            onClick={() => onOpen({ ...opened, view: 'page' })}
          >
            Update
          </Button>
        ) : broken ? (
          <Button
            type="button"
            variant="outline"
            aria-label={`${W.INSTALL_AGAIN}: ${name}`}
            disabled={busy}
            onClick={again}
          >
            {W.INSTALL_AGAIN}
          </Button>
        ) : undefined
      }
      action={
        <DropdownMenu>
          <DropdownMenuTrigger
            render={
              <Button
                type="button"
                variant="quiet"
                size="icon"
                disabled={busy}
                aria-label={`More for ${name}`}
              />
            }
          >
            <Ellipsis aria-hidden />
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="min-w-44">
            {install?.step === 'failed' ? (
              <DropdownMenuItem onClick={() => onDismiss(install)}>
                Dismiss the failed install
              </DropdownMenuItem>
            ) : null}
            {now && !next && !listed && !moves && !broken ? (
              <DropdownMenuItem onClick={again}>
                {W.INSTALL_AGAIN}
              </DropdownMenuItem>
            ) : null}
            {before && !(install && isRunning(install)) ? (
              <DropdownMenuItem onClick={() => onBack(before.fingerprint)}>
                {W.goBack(before.version, now?.version)}
              </DropdownMenuItem>
            ) : null}
            <DropdownMenuItem
              variant="destructive"
              onClick={() => onRemove(name)}
            >
              Remove
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      }
    />
  )
}

function Name({
  id,
  name,
  version,
}: {
  id: string
  name: string
  version?: string
}) {
  return (
    <span className="flex min-w-0 items-center gap-2">
      <HarnessMark harness={{ id, name }} />
      <span className="truncate">{name}</span>
      {version ? (
        <span className="truncate text-sm font-normal text-ink-faint tabular-nums">
          {version}
        </span>
      ) : null}
    </span>
  )
}
