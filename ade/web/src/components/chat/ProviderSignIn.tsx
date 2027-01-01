import { SquareTerminal } from '@iii-workers/icons'
import { useCallback, useEffect, useState } from 'react'
import {
  ClaudeInstallLine,
  ClaudeInstallLog,
} from '@/components/onboarding/ClaudeInstallLine'
import { CommandLine, Terminal } from '@/components/onboarding/parts'
import { ScanButton } from '@/components/onboarding/ScanButton'
import { useClaudeInstall } from '@/components/onboarding/use-claude-install'
import { Button } from '@/components/shadcn/button'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { INSTALL_BY_HAND, TRY_AGAIN } from '@/lib/claude-sign-in-words'
import { scanMachine } from '@/lib/onboarding/api'
import {
  CLAUDE_INSTALL_COMMAND,
  DEVICE_PROVIDERS,
  SUBSCRIPTION_PROVIDERS,
} from '@/lib/onboarding/catalog'
import { claudeCommand } from '@/lib/onboarding/claude-install'
import type { ToolScan } from '@/lib/onboarding/plan'
import { DeviceSignIn } from './DeviceSignIn'
import { SignInHead } from './SignInHead'

/** An older provider-claude-code, which has no install to run. */
const CANNOT_INSTALL =
  "This version of provider-claude-code cannot install it from here. Run this in a terminal on the engine's computer, then scan again."

/**
 * One scan per page: the CLIs and their sign-in do not change under a form.
 * A scan that found no Claude Code is not kept: an install from this card
 * may end while the card is closed.
 */
let scan: Promise<ToolScan[]> | null = null

function scanOnce(): Promise<ToolScan[]> {
  scan ??= scanMachine().then(
    (tools) => {
      if (tools.some((tool) => tool.id === 'claude-code' && !tool.installed)) {
        scan = null
      }
      return tools
    },
    () => {
      scan = null
      return []
    },
  )
  return scan
}

/**
 * Authentication for a provider that signs in on its own (no API key): a
 * device-flow provider (GitHub Copilot) signs in from here; a subscription
 * provider shows the local CLI sign-in it uses, the same fact the setup
 * wizard shows; any other one says where its login lives. Claude Code
 * missing from this machine is installed from here, at the person's click.
 */
export function ProviderSignIn({ providerId }: { providerId: string }) {
  const device = DEVICE_PROVIDERS.find(
    (entry) => entry.providerId === providerId,
  )
  return device ? (
    <DeviceSignIn provider={device} />
  ) : (
    <CliSignIn providerId={providerId} />
  )
}

function CliSignIn({ providerId }: { providerId: string }) {
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const subscription = SUBSCRIPTION_PROVIDERS.find(
    (entry) => entry.providerId === providerId,
  )
  const [tool, setTool] = useState<ToolScan | null | undefined>(
    subscription ? undefined : null,
  )

  useEffect(() => {
    if (!subscription) return
    let cancelled = false
    void scanOnce().then((tools) => {
      if (!cancelled) {
        setTool(tools.find((entry) => entry.id === subscription.toolId) ?? null)
      }
    })
    return () => {
      cancelled = true
    }
  }, [subscription])

  // A scan from before the install's end says nothing: read the machine again.
  const [scanning, setScanning] = useState(false)
  const rescan = useCallback(() => {
    scan = null
    setScanning(true)
    void scanOnce().then((tools) => {
      const found = tools.find((entry) => entry.id === subscription?.toolId)
      if (found) setTool(found)
      setScanning(false)
    })
  }, [subscription])

  const claudeCode = subscription?.toolId === 'claude-code'
  // Only a scan that answered can say it is missing.
  const missing = claudeCode && tool?.installed === false && !tool.signed_in
  // Nothing is downloaded that the person did not ask for.
  const [asked, setAsked] = useState(false)
  const install = useClaudeInstall(asked && missing, rescan)
  const { outcome } = install
  const installing = asked && missing && !outcome
  const failure = outcome?.kind === 'failed' ? outcome : null
  // Installed a moment ago, before the scan that follows has seen it.
  const installed = outcome?.kind === 'succeeded' ? outcome : null
  const cliInstalled = tool?.installed || installed !== null
  const claudePath = tool?.binary_path ?? installed?.path

  return (
    <section
      aria-label="Sign-in"
      className="flex flex-col gap-3 font-inter text-sm text-ink"
    >
      <SignInHead
        icon={SquareTerminal}
        title="Sign-in"
        state={
          !subscription || tool === undefined
            ? undefined
            : tool?.signed_in
              ? { kind: 'ok', label: 'Signed in' }
              : { kind: 'needed', label: 'Not signed in' }
        }
      />
      <p className="text-sm text-pretty text-ink-faint">
        {subscription
          ? tool?.signed_in
            ? `Uses your ${subscription.title} sign-in on this machine: ${subscription.plan}, no API key.`
            : cliInstalled
              ? `${subscription.title} is installed but not signed in. Sign in with its CLI on this machine, then refresh the models.`
              : `Uses a ${subscription.title} sign-in on this machine; the CLI was not found here.`
          : 'This provider signs in on its own; there is no API key to set here.'}
      </p>
      {tool?.credentials_path ? (
        <span
          data-keep-mono
          className="font-mono text-body wrap-anywhere text-ink-faint"
        >
          {tool.credentials_path}
        </span>
      ) : null}
      {installing ? (
        install.progress ? (
          <ClaudeInstallLine progress={install.progress} />
        ) : null
      ) : missing && !installed ? (
        <>
          {failure ? (
            <>
              <p role="alert" className="text-pretty break-words text-alert">
                {failure.error}
              </p>
              <ClaudeInstallLog log={failure.log} />
            </>
          ) : null}
          {outcome ? (
            <>
              <p className="text-pretty text-ink-faint">
                {failure ? INSTALL_BY_HAND : CANNOT_INSTALL}
              </p>
              <Terminal>
                <CommandLine command={CLAUDE_INSTALL_COMMAND} />
              </Terminal>
            </>
          ) : null}
          {outcome && !failure ? (
            <span className="self-start">
              <ScanButton
                scanning={scanning}
                onScan={rescan}
                variant="outline"
              />
            </span>
          ) : (
            <Button
              variant={failure ? 'secondary' : 'default'}
              size={phone ? 'touch' : 'lg'}
              className={phone ? undefined : 'self-start'}
              onClick={failure ? install.retry : () => setAsked(true)}
            >
              {failure ? TRY_AGAIN : `Install ${subscription?.title}`}
            </Button>
          )}
        </>
      ) : claudeCode && cliInstalled && !tool?.signed_in && claudePath ? (
        <Terminal>
          <CommandLine
            command={claudeCommand(claudePath)}
            note={subscription?.signInNote}
          />
        </Terminal>
      ) : null}
    </section>
  )
}
