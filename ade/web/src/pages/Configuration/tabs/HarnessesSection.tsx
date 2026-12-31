import { useCallback, useEffect, useRef, useState } from 'react'
import { AcpSignInDialog } from '@/components/chat/AcpSignInDialog'
import { HarnessMark } from '@/components/chat/HarnessMark'
import { HarnessModelsDialog } from '@/components/chat/HarnessModelsDialog'
import { Button } from '@/components/shadcn/button'
import { useConfirm } from '@/components/ui/ConfirmDialog'
import { useChatSettings } from '@/hooks/use-chat-settings'
import * as W from '@/lib/acp-sign-in-words'
import { getDefaultBackend } from '@/lib/backend'
import {
  type AcpAgentRow,
  listAcpAgents,
  probeAcpAgent,
  signOutAcpAgent,
} from '@/lib/backend/acp-sign-in'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { errText } from '@/lib/errors'
import {
  DEFAULT_HARNESS_ID,
  type HarnessEntry,
  harnessEntry,
  harnessStateLabel,
  refreshHarnessCatalog,
  useHarnessCatalog,
} from '@/lib/harnesses'
import { requestModelLibrary } from '@/lib/model-library/open'
import { cn } from '@/lib/utils'
import {
  SettingsList,
  SettingsRow,
  SettingsSection,
} from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

function stateClass(entry: HarnessEntry): string {
  switch (entry.state) {
    case 'sign_in':
      return 'text-warn'
    case 'install':
      return 'text-ink'
    default:
      return 'text-ink-faint'
  }
}

/**
 * Settings › Harnesses (chat harnesses M2): the harnesses on this engine and
 * their state, and the default a new chat starts on. iii's model layer (the
 * providers, their keys and sign-ins) is filed under iii (D15). Renders only
 * on an engine with the catalogue; read again each time it shows. With
 * acp-client's sign-in, an ACP agent's row signs it in or out.
 */
export function HarnessesSection({ onClose }: { onClose?: () => void }) {
  const caps = useChatCapabilities(getDefaultBackend().id === 'real')
  const catalog = useHarnessCatalog(caps.harnesses)
  const [agents, setAgents] = useState<AcpAgentRow[]>([])
  // By agent, and kept after the window closes: each dialog reads on until
  // its sign-in ends.
  const [signIns, setSignIns] = useState<
    Record<string, { agent: string; name: string }>
  >({})
  const [signInShown, setSignInShown] = useState<string | null>(null)
  // Per agent: two sign-outs can run at once.
  const [signingOut, setSigningOut] = useState<Record<string, boolean>>({})
  const [signOutErrors, setSignOutErrors] = useState<
    Record<string, string | undefined>
  >({})
  const [modelsOf, setModelsOf] = useState<HarnessEntry | null>(null)
  const { newChats } = useChatSettings(getDefaultBackend().id === 'real')
  const readSeq = useRef(0)
  const { confirm, dialog } = useConfirm()

  /** `fresh` after a sign-in or sign-out: a read from before it is too old. */
  const reload = useCallback(
    (fresh = false) => {
      void refreshHarnessCatalog(fresh)
      if (!caps.agentSignIn) return
      const seq = ++readSeq.current
      // A failed read keeps the last rows.
      listAcpAgents().then(
        (rows) => seq === readSeq.current && setAgents(rows),
        () => {},
      )
    },
    [caps.agentSignIn],
  )
  useEffect(() => {
    if (caps.harnesses) reload()
  }, [caps.harnesses, reload])
  if (!caps.harnesses) return null
  // The model for new chats, below, brings its harness.
  const first = harnessEntry(
    catalog,
    newChats?.default?.harness ?? catalog.default,
  )
  const agentOf = (harness: string) =>
    caps.agentSignIn ? agents.find((a) => a.harness === harness) : undefined

  const signOut = async (agent: string, name: string) => {
    const yes = await confirm({
      title: W.signOutTitle(name),
      description: W.signOutBody(name),
      confirmLabel: W.SIGN_OUT,
      cancelLabel: W.CANCEL,
    })
    if (!yes) return
    setSigningOut((s) => ({ ...s, [agent]: true }))
    setSignOutErrors((e) => ({ ...e, [agent]: undefined }))
    try {
      const row = await signOutAcpAgent(agent)
      // The reload below drops every read that started before this answer.
      setAgents((rows) => rows.map((r) => (r.agent === row.agent ? row : r)))
    } catch (error) {
      setSignOutErrors((e) => ({ ...e, [agent]: errText(error) }))
    } finally {
      setSigningOut((s) => ({ ...s, [agent]: false }))
      reload(true)
    }
  }

  return (
    <SettingsSection
      id={GENERAL_ANCHOR.harnesses}
      title="Harnesses"
      description="What runs your chats. iii keeps the transcript and your approvals either way."
    >
      <SettingsList>
        <SettingsRow
          id={GENERAL_ANCHOR.harnessDefault}
          label="Default for new chats"
          description="You can switch before the first message."
          control={
            <span className="flex items-center gap-2 text-sm text-ink">
              <HarnessMark harness={first} />
              {first.name}
            </span>
          }
        />
        {catalog.harnesses.map((entry) => {
          const agent = agentOf(entry.id)
          // On a signed-out row a failed sign-out says nothing any more.
          const failure =
            agent && !agent.canSignIn ? signOutErrors[agent.agent] : undefined
          // Signed out with a button: the text about a command is hidden.
          const text =
            entry.detail && entry.state !== 'ready' && !agent?.canSignIn
              ? entry.detail
              : entry.description
          return (
            <SettingsRow
              key={entry.id}
              data-harness-setting={entry.id}
              label={
                <span className="flex min-w-0 items-center gap-2">
                  <HarnessMark harness={entry} />
                  <span className="truncate">{entry.name}</span>
                  <span className="truncate font-mono text-meta font-normal text-ink-faint">
                    {entry.worker}
                  </span>
                </span>
              }
              description={
                failure ? (
                  <>
                    {text}
                    <span role="alert" className="block text-alert">
                      {failure}
                    </span>
                  </>
                ) : (
                  text
                )
              }
              control={
                <span
                  className={cn(
                    'flex items-center gap-2 text-sm',
                    agent?.canSignIn ? 'text-warn' : stateClass(entry),
                  )}
                >
                  {agent?.canSignIn
                    ? 'Signed out'
                    : harnessStateLabel(entry, '')}
                  {caps.harnessModels &&
                  entry.id !== DEFAULT_HARNESS_ID &&
                  entry.state === 'ready' &&
                  entry.capabilities.model ? (
                    <Button
                      type="button"
                      variant="quiet"
                      size="sm"
                      aria-label={`Models of ${entry.name}`}
                      onClick={() => setModelsOf(entry)}
                    >
                      Models
                    </Button>
                  ) : null}
                </span>
              }
              action={
                agent?.canSignIn ? (
                  <Button
                    type="button"
                    variant="outline"
                    aria-label={`Sign in to ${entry.name}`}
                    onClick={() => {
                      const target = { agent: agent.agent, name: entry.name }
                      setSignIns((s) => ({ ...s, [target.agent]: target }))
                      setSignInShown(target.agent)
                    }}
                  >
                    Sign in
                  </Button>
                ) : agent?.canSignOut ? (
                  <Button
                    type="button"
                    variant="outline"
                    aria-label={
                      signingOut[agent.agent]
                        ? `Signing out of ${entry.name}…`
                        : `Sign out of ${entry.name}`
                    }
                    disabled={signingOut[agent.agent]}
                    focusableWhenDisabled
                    onClick={() => void signOut(agent.agent, entry.name)}
                  >
                    {signingOut[agent.agent] ? W.SIGNING_OUT : W.SIGN_OUT}
                  </Button>
                ) : entry.id === DEFAULT_HARNESS_ID &&
                  entry.capabilities.model ? (
                  <Button
                    type="button"
                    variant="outline"
                    onClick={() => {
                      onClose?.()
                      requestModelLibrary()
                    }}
                  >
                    Providers
                  </Button>
                ) : undefined
              }
            />
          )
        })}
      </SettingsList>
      {dialog}
      {modelsOf ? (
        <HarnessModelsDialog
          harness={modelsOf}
          onClose={() => setModelsOf(null)}
        />
      ) : null}
      {/* Not under the capability: a worker restart must not unmount it. */}
      {Object.values(signIns).map((target) => (
        <AcpSignInDialog
          key={target.agent}
          target={target}
          open={signInShown === target.agent}
          onOpenChange={(open) => setSignInShown(open ? target.agent : null)}
          onEnded={(done) => {
            setSignOutErrors((e) => ({ ...e, [target.agent]: undefined }))
            reload(true)
            // Not done: the worker probes the agent now, and the read above
            // may come first. The probe call waits for that one.
            if (!done)
              probeAcpAgent(target.agent).then(
                () => reload(true),
                () => {},
              )
          }}
        />
      ))}
    </SettingsSection>
  )
}
