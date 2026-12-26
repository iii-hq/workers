// First: scope storage to this tab's engine before any module reads it.
import './boot-engine'
import * as Icons from '@iii-workers/icons'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import * as React from 'react'
import { StrictMode } from 'react'
import * as JsxRuntime from 'react/jsx-runtime'
import * as ReactDOM from 'react-dom'
import * as ReactDOMClient from 'react-dom/client'
import { createRoot } from 'react-dom/client'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { ConsoleDateTime } from '@/hooks/use-console-date-time'
import {
  normalizeLegacyControlPlaneHash,
  replaceHash,
  routeFromHash,
  standaloneRouteFromHash,
} from '@/hooks/use-hash-route'
import { sideChatsLeftByClosedTabs } from '@/lib/chat-aside'
import { buildConsoleApi } from '@/lib/console-api'
import { installRandomUUIDPolyfill } from '@/lib/crypto-polyfill'
import { getIiiClient } from '@/lib/iii-client'
import { installRefreshTurn } from '@/lib/refresh-turn'
import { registerServiceWorker } from '@/lib/register-service-worker'
import { reloadOnStaleChunk } from '@/lib/reload-on-stale-chunk'
import { settingsCode } from '@/lib/screen-code'
import { initTelemetry } from '@/lib/telemetry'
import { setUiAssetsStatus } from '@/lib/ui-slots'
import { App } from './App'
import './index.css'
import { Standalone } from './Standalone'

// Back-fills crypto.randomUUID on insecure origins (http://<LAN-IP>) —
// iii-browser-sdk ≤ 0.21.6 calls it bare on every invocation. The module
// also self-installs on import (which biome sorts before './App', the
// SDK-bearing graph); this explicit call is the tree-shake-proof anchor
// (main.test.ts guards both). Runs before the injectable-UI boot below —
// getIiiClient() is exactly the SDK path that needs it.
installRandomUUIDPolyfill()

// Refresh buttons everywhere (console and worker pages) turn when pressed.
installRefreshTurn()

// Counts this tab as an open ADE from the start, whatever page it shows:
// side chats end once every tab is closed (see the function).
void sideChatsLeftByClosedTabs()

/**
 * Injectable-UI boot contract: the global goes up before anything else can
 * run, so the `/vendor/*` shims (resolved through the static import map in
 * index.html) can re-export the console's own React instance to injected
 * scripts. `api` fills in once the shared engine client resolves, `Lucide`
 * once its file is here; injected modules are only ever imported by the
 * loader, which starts after both — so they never observe either missing.
 */
const bootGlobal: NonNullable<Window['__III_CONSOLE__']> = {
  React,
  ReactDOM,
  ReactDOMClient,
  JsxRuntime,
  // The icon set (packages/icons, Iconly Bold), so `@iii-workers/icons`
  // stays external in worker builds (/vendor/icons.js).
  Icons,
  Lucide: null,
  api: null,
}
window.__III_CONSOLE__ = bootGlobal

// The app renders before the asynchronous engine bootstrap settles. Mark the
// injected-UI slots as loading synchronously so configuration editors do not
// mistake a not-yet-registered override for a genuinely absent one.
setUiAssetsStatus('loading')
// /vendor/lucide-react.js, for worker pages built outside this repo (the
// starter templates) or released before it had icons of its own. The app
// itself has no use for it and does not wait. Should it fail to load, those
// pages do too, and no others.
const lucide = import('lucide-react').catch((err) => {
  console.error('[iii-ui] lucide-react could not be loaded', err)
  return null
})
const injectableUiRuntime = getIiiClient().then(async (client) => {
  const api = buildConsoleApi(client)
  bootGlobal.Lucide = await lucide
  bootGlobal.api = api
  Object.freeze(bootGlobal)
  return { client, api }
})
void injectableUiRuntime.catch((err) => {
  setUiAssetsStatus('unavailable')
  console.error('[iii-ui] loader not started — engine client failed', err)
})

const favicon =
  document.querySelector<HTMLLinkElement>('link[rel="icon"]') ??
  document.createElement('link')
favicon.rel = 'icon'
favicon.type = 'image/svg+xml'
favicon.href = new URL('./icons/icon.svg', document.baseURI).href
if (!favicon.isConnected) document.head.appendChild(favicon)
registerServiceWorker()
reloadOnStaleChunk()
void initTelemetry()

const root = document.getElementById('root')
if (!root) throw new Error('missing #root container')

// `#/worker/<scope>` and `#/traces` boot the standalone shell — one surface,
// no workspace — instead of the app. The two never share a document:
// crossing that line by hash reloads into the other. Settings are the one
// hash both shells own (`#/configuration…` opens the overlay in place).
const migratedHash = normalizeLegacyControlPlaneHash(window.location.hash)
if (migratedHash) replaceHash(migratedHash)
const standalone = standaloneRouteFromHash(window.location.hash) !== null
window.addEventListener('hashchange', () => {
  let hash = window.location.hash
  const migrated = normalizeLegacyControlPlaneHash(hash)
  if (migrated) {
    replaceHash(migrated)
    hash = migrated
  }
  const now = standaloneRouteFromHash(hash) !== null
  const crosses = standalone
    ? !now && routeFromHash(hash) !== 'configuration'
    : now
  if (crosses) window.location.reload()
})
const Root = standalone ? Standalone : App

// Agentation's annotation toolbar, in dev builds only (the import is dropped
// from production). Annotations sync to the agentation MCP server on 4747
// when one runs; without it the toolbar still copies its notes.
const DevAgentation = import.meta.env.DEV
  ? React.lazy(() =>
      import('agentation').then(({ Agentation }) => ({
        default: () => (
          <Agentation endpoint="http://localhost:4747" appName="ADE" />
        ),
      })),
    )
  : null

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      refetchOnWindowFocus: false,
      retry: 1,
      staleTime: 1_000,
    },
  },
})

// Settings cover the window: a page loaded on them waits for their code, or it
// would show the workspace first. Not a top-level await: their code imports
// from the main script, so each would wait for the other.
const opening =
  routeFromHash(window.location.hash) === 'configuration'
    ? settingsCode.preload()
    : Promise.resolve()
void opening.then(() =>
  createRoot(root).render(
    <StrictMode>
      <QueryClientProvider client={queryClient}>
        <ConsoleDateTime />
        <TooltipProvider>
          <Root injectableUiRuntime={injectableUiRuntime} />
          {DevAgentation ? (
            <React.Suspense fallback={null}>
              <DevAgentation />
            </React.Suspense>
          ) : null}
        </TooltipProvider>
      </QueryClientProvider>
    </StrictMode>,
  ),
)
