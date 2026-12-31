// First: scope storage to this tab's engine before any module reads it.
import './boot-engine'
import * as Icons from '@iii-workers/icons'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
// Compatibility only: worker pages built outside this repo (the starter
// templates) still import `lucide-react`; nothing in this repo does.
import * as Lucide from 'lucide-react'
import * as React from 'react'
import { StrictMode } from 'react'
import * as JsxRuntime from 'react/jsx-runtime'
import * as ReactDOM from 'react-dom'
import * as ReactDOMClient from 'react-dom/client'
import { createRoot } from 'react-dom/client'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { EngineChoices } from '@/hooks/engine-choices'
import { ConsoleDateTime } from '@/hooks/use-console-date-time'
import {
  normalizeLegacyControlPlaneHash,
  replaceHash,
  routeFromHash,
  standaloneRouteFromHash,
} from '@/hooks/use-hash-route'
import { followThemePreference, repaintTheme } from '@/hooks/use-theme'
import { startAppearance } from '@/lib/appearance-prefs'
import { sideChatsLeftByClosedTabs } from '@/lib/chat-aside'
import { startChatPicture } from '@/lib/chat-picture/chat-picture'
import { buildConsoleApi } from '@/lib/console-api'
import { installRandomUUIDPolyfill } from '@/lib/crypto-polyfill'
import { getIiiClient } from '@/lib/iii-client'
import { partKinds } from '@/lib/parts/kinds'
import { changedByAgents } from '@/lib/personal/by-agent'
import { settingsInUse } from '@/lib/personal/personal-setting'
import { installRefreshTurn } from '@/lib/refresh-turn'
import { registerServiceWorker } from '@/lib/register-service-worker'
import { reloadOnStaleChunk } from '@/lib/reload-on-stale-chunk'
import { repaintStyle, styleKind } from '@/lib/style/style-kind'
import { initTelemetry } from '@/lib/telemetry'
import { keepCopies, subscribeColors } from '@/lib/theme/colors'
import { subscribeThemes } from '@/lib/theme/library'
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

// This device's theme, contrast, chat width and panel speed, before anything
// renders.
startAppearance(() => {
  repaintTheme()
  repaintStyle()
})
followThemePreference()
subscribeThemes(repaintTheme)
subscribeColors(() => {
  keepCopies()
  repaintTheme()
})
styleKind.subscribe(repaintStyle)
startChatPicture()

// Refresh buttons everywhere (console and worker pages) turn when pressed.
installRefreshTurn()

// Counts this tab as an open ADE from the start, whatever page it shows:
// side chats end once every tab is closed (see the function).
void sideChatsLeftByClosedTabs()

/**
 * Injectable-UI boot contract: the global goes up before anything else can
 * run, so the `/vendor/*` shims (resolved through the static import map in
 * index.html) can re-export the console's own React instance to injected
 * scripts. `api` fills in once the shared engine client resolves; injected
 * modules are only ever imported by the loader, which starts after that —
 * so they never observe `api: null`.
 */
const bootGlobal: NonNullable<Window['__III_CONSOLE__']> = {
  React,
  ReactDOM,
  ReactDOMClient,
  JsxRuntime,
  // The icon set (packages/icons, Iconly Bold), so `@iii-workers/icons`
  // stays external in worker builds (/vendor/icons.js).
  Icons,
  // /vendor/lucide-react.js, for worker pages built outside this repo only.
  Lucide,
  api: null,
}
window.__III_CONSOLE__ = bootGlobal

// The app renders before the asynchronous engine bootstrap settles. Mark the
// injected-UI slots as loading synchronously so configuration editors do not
// mistake a not-yet-registered override for a genuinely absent one.
setUiAssetsStatus('loading')
const injectableUiRuntime = getIiiClient().then((client) => {
  const api = buildConsoleApi(client)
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

createRoot(root).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <ConsoleDateTime />
      <EngineChoices
        choices={[...partKinds, ...settingsInUse(), changedByAgents]}
      />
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
)
