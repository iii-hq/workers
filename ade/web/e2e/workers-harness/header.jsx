import { QueryClientProvider } from '@tanstack/react-query'
import { useEffect, useState } from 'react'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { WorkspaceHeader } from '@/components/workspace/WorkspaceHeader'
import { useWorkspaceTabs } from '@/hooks/use-workspace-tabs'
import { describeMachine, registerExtPage, setPageNeeds } from '@/lib/ui-slots'
import { extPageIdForScreen } from '@/lib/workspace-tabs'
import { harness } from './mock-iii.js'

const parameters = new URLSearchParams(location.search)

// `header=worker`: a worker's page that opens first, its number and the
// machine's name; `header=none`: a console with no such worker. `tabs=mine`:
// a person with tabs to come back to; `tabs=wide`: the one in front holds
// several screens. `needs=0`: nothing needs them.
if (parameters.get('tabs') === 'mine')
  harness.layout = {
    tabs: [
      { id: 'tab-1', columns: 1, screens: ['traces'] },
      { id: 'tab-2', columns: 1, screens: ['ext:page-a'] },
    ],
    activeTabId: 'tab-1',
  }

if (parameters.get('tabs') === 'wide')
  harness.layout = {
    tabs: [
      {
        id: 'tab-1',
        columns: 4,
        screens: ['ext:page-a', 'chat', 'traces', 'chat'],
      },
      { id: 'tab-2', columns: 1, screens: ['chat'] },
    ],
    activeTabId: 'tab-1',
  }

const worker = {}
function arrives() {
  registerExtPage({
    id: 'page-a',
    title: 'Activity',
    scope: 'worker-a',
    path: 'worker-a/page.js',
    opensFirst: true,
    render: () => null,
  })
  setPageNeeds(worker, 'page-a', Number(parameters.get('needs') ?? 3))
  describeMachine(worker, {
    name: 'Machine A',
    others: {
      label: '1 other machine',
      detail: 'Open in iii cloud',
      needs: 2,
      href: 'https://cloud.example.com/account/machines',
    },
  })
}

function Header() {
  const workspace = useWorkspaceTabs()
  const [panel, setPanel] = useState(0)
  // A worker's script loads after the console's first paint.
  useEffect(() => {
    if (parameters.get('header') !== 'worker') return
    const timer = setTimeout(arrives, 50)
    return () => clearTimeout(timer)
  }, [])
  const screens = workspace.activeTab.screens.map((screen) =>
    screen && extPageIdForScreen(screen) ? 'Page A' : screen,
  )
  return (
    <div className="flex h-dvh flex-col bg-background text-foreground">
      <WorkspaceHeader
        workspace={workspace}
        onCloseTab={workspace.closeTab}
        mobilePanelIndex={panel}
        onMobilePanelIndexChange={setPanel}
        settingsOpen={false}
        onToggleSettings={() => {}}
        onOpenPalette={() => {}}
        theme="system"
        onThemeChange={() => {}}
      />
      <main className="p-6 font-inter text-sm">{screens.join(' + ')}</main>
    </div>
  )
}

export function HeaderPreview({ client }) {
  return (
    <QueryClientProvider client={client}>
      <TooltipProvider>
        <Header />
      </TooltipProvider>
    </QueryClientProvider>
  )
}
