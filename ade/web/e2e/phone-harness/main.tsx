// First: the scene's engine is in place before the app's modules run.
import './boot'
import * as Icons from '@iii-workers/icons'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import * as Lucide from 'lucide-react'
import * as React from 'react'
import { StrictMode } from 'react'
import * as JsxRuntime from 'react/jsx-runtime'
import * as ReactDOM from 'react-dom'
import * as ReactDOMClient from 'react-dom/client'
import { createRoot } from 'react-dom/client'
import { App } from '@/App'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { ConsoleDateTime } from '@/hooks/use-console-date-time'
import { buildConsoleApi } from '@/lib/console-api'
import { installRandomUUIDPolyfill } from '@/lib/crypto-polyfill'
import { getIiiClient } from '@/lib/iii-client'
import { installRefreshTurn } from '@/lib/refresh-turn'
import { setUiAssetsStatus } from '@/lib/ui-slots'
import '@/index.css'

/*
 * src/main.tsx without what reaches out of the page: no telemetry, no service
 * worker, no annotation toolbar.
 */

installRandomUUIDPolyfill()
installRefreshTurn()

const shared: NonNullable<Window['__III_CONSOLE__']> = {
  React,
  ReactDOM,
  ReactDOMClient,
  JsxRuntime,
  Icons,
  Lucide,
  api: null,
}
window.__III_CONSOLE__ = shared

setUiAssetsStatus('loading')
const injectableUiRuntime = getIiiClient().then((client) => {
  const api = buildConsoleApi(client)
  shared.api = api
  return { client, api }
})

const queryClient = new QueryClient({
  defaultOptions: {
    queries: { refetchOnWindowFocus: false, retry: 1, staleTime: 1_000 },
  },
})

const root = document.getElementById('root')
if (!root) throw new Error('missing #root container')
createRoot(root).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <ConsoleDateTime />
      <TooltipProvider>
        <App injectableUiRuntime={injectableUiRuntime} />
      </TooltipProvider>
    </QueryClientProvider>
  </StrictMode>,
)
window.__PHONE_HARNESS__?.mounted()
