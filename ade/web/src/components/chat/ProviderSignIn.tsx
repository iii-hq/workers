import { LoaderCircle, SquareTerminal } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { Chip } from '@/components/ui/Chip'
import { scanMachine } from '@/lib/onboarding/api'
import {
  type DeviceProvider,
  SUBSCRIPTION_PROVIDERS,
} from '@/lib/onboarding/catalog'
import {
  deviceProviderFor,
  discoverDeviceProviders,
} from '@/lib/onboarding/device-providers'
import type { ToolScan } from '@/lib/onboarding/plan'
import { DeviceSignIn } from './DeviceSignIn'

/** One scan per page: the CLIs and their sign-in do not change under a form. */
let scan: Promise<ToolScan[]> | null = null

function scanOnce(): Promise<ToolScan[]> {
  scan ??= scanMachine().catch(() => {
    scan = null
    return []
  })
  return scan
}

/**
 * The device sign-in the running provider offers, read from the engine's
 * function registry: `undefined` while that is being read, `null` when it
 * offers none.
 */
export function useDeviceProvider(
  providerId: string,
): DeviceProvider | null | undefined {
  const [found, setFound] = useState<DeviceProvider | null | undefined>(
    undefined,
  )
  useEffect(() => {
    let cancelled = false
    setFound(undefined)
    void discoverDeviceProviders()
      .catch(() => [] as DeviceProvider[])
      .then((discovered) => {
        if (cancelled) return
        setFound(deviceProviderFor(providerId, true, discovered) ?? null)
      })
    return () => {
      cancelled = true
    }
  }, [providerId])
  return found
}

/**
 * Authentication for a provider that signs in on its own (no API key): a
 * provider whose worker signs in with a device code (GitHub Copilot, Codex)
 * signs in from here; a subscription provider without that shows the local
 * CLI sign-in it uses, the same fact the setup wizard shows; any other one
 * says where its login lives.
 */
export function ProviderSignIn({ providerId }: { providerId: string }) {
  const device = useDeviceProvider(providerId)
  if (device === undefined) {
    return (
      <p
        role="status"
        className="flex items-center gap-2 px-1 font-sans text-body text-ink-faint"
      >
        <LoaderCircle className="iii-ui-spin size-4 shrink-0" aria-hidden />
        Checking how this provider signs in…
      </p>
    )
  }
  return device ? (
    <DeviceSignIn provider={device} />
  ) : (
    <CliSignIn providerId={providerId} />
  )
}

function CliSignIn({ providerId }: { providerId: string }) {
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

  return (
    <section
      aria-label="Sign-in"
      className="flex flex-col gap-3 rounded-xl bg-surface p-5 font-inter text-sm text-ink ring-1 ring-inset ring-edge"
    >
      <header className="flex items-center justify-between gap-3">
        <span className="flex min-w-0 items-center gap-2.5">
          <SquareTerminal
            className="size-4 shrink-0 text-ink-faint"
            aria-hidden
          />
          <span className="text-sm font-medium text-ink">Sign-in</span>
        </span>
        {subscription && tool !== undefined ? (
          <Chip tone={tool?.signed_in ? 'success' : 'warning'}>
            {tool?.signed_in ? 'Signed in' : 'Not signed in'}
          </Chip>
        ) : null}
      </header>
      <p className="text-sm leading-relaxed text-ink-faint">
        {subscription
          ? tool?.signed_in
            ? `Uses your ${subscription.title} sign-in on the computer running iii — ${subscription.plan}, no API key.`
            : tool?.installed
              ? `${subscription.title} is installed but not signed in. Sign in with its CLI on the computer running iii, then refresh the models.`
              : `Uses a ${subscription.title} sign-in on the computer running iii; the CLI was not found there.`
          : 'This provider signs in on its own; there is no API key to set here.'}
      </p>
      {tool?.credentials_path ? (
        <span data-keep-mono className="font-mono text-body text-ink-faint">
          {tool.credentials_path}
        </span>
      ) : null}
    </section>
  )
}
