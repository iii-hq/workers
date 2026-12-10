import { type Host, PageHeader, PageMain, type PageRenderProps, PageShell, Tabs, TabsList, TabsTrigger } from '@iii-dev/console-ui'
import { useContainerNarrow, usePaneState } from '@iii-dev/console-ui/hooks'
import { FlaskConical, History, Lightbulb, Settings, Wrench } from 'lucide-react'
import { useMemo, useState } from 'react'
import { createEvalApi } from './api'
import { FixesTab } from './fixes'
import { OpportunitiesTab } from './opportunities'
import { RunsTab } from './runs'
import { SettingsTab } from './settings'

type TabId = 'opportunities' | 'fixes' | 'runs' | 'settings'

export function EvalPage({ host, onRequestClose, paneId, tabId, setDirty }: PageRenderProps & { host: Host }) {
  const api = useMemo(() => createEvalApi(host), [host])
  const { ref, narrow } = useContainerNarrow({ below: 760 })
  const [tab, setTab] = usePaneState<TabId>(`eval:tab:${paneId || tabId}`, 'opportunities')
  const [oppId, setOppId] = useState<string | null>(null)
  const [fixId, setFixId] = useState<string | null>(null)
  const [caseKey, setCaseKey] = useState<string | null>(null)

  const nav = {
    openFix: (id: string) => {
      setFixId(id)
      setTab('fixes')
    },
    openOpportunity: (id: string) => {
      setOppId(id)
      setTab('opportunities')
    },
    openCase: (key: string) => {
      setCaseKey(key)
      setTab('runs')
    },
  }

  return (
    <PageShell className="eval-ui-shell">
      <PageHeader
        icon={<FlaskConical size={16} aria-hidden />}
        title="eval"
        description="Where the Harness wastes tokens or fails in real E2E runs, and fixes proven before the pull request"
        onClose={onRequestClose}
      />
      <PageMain className="eval-ui-main">
        <div className="eval-ui-root" ref={ref} data-narrow={narrow ? '' : undefined}>
          <Tabs className="eval-ui-tabs" value={tab} onValueChange={(v) => setTab(v as TabId)}>
            <TabsList variant="line" aria-label="eval sections">
              <TabsTrigger value="opportunities" icon={<Lightbulb size={16} aria-hidden />}>Opportunities</TabsTrigger>
              <TabsTrigger value="fixes" icon={<Wrench size={16} aria-hidden />}>Fixes</TabsTrigger>
              <TabsTrigger value="runs" icon={<History size={16} aria-hidden />}>Runs</TabsTrigger>
              <TabsTrigger value="settings" icon={<Settings size={16} aria-hidden />}>Settings</TabsTrigger>
            </TabsList>
          </Tabs>
          <div className="eval-ui-content">
            {tab === 'opportunities' ? <OpportunitiesTab api={api} narrow={narrow} nav={nav} selected={oppId} setSelected={setOppId} /> : null}
            {tab === 'fixes' ? <FixesTab api={api} narrow={narrow} selected={fixId} setSelected={setFixId} openOpportunity={nav.openOpportunity} /> : null}
            {tab === 'runs' ? <RunsTab api={api} narrow={narrow} caseKey={caseKey} setCaseKey={setCaseKey} openFix={nav.openFix} /> : null}
            {tab === 'settings' ? <SettingsTab api={api} setDirty={setDirty} /> : null}
          </div>
        </div>
      </PageMain>
    </PageShell>
  )
}
