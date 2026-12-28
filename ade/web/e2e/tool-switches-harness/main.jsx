/*
 * The real Settings › Chat › Skills and servers over an in-memory engine
 * (./mock-iii.js), or with `?project=edit|new` the real project dialog. No
 * socket, no live engine.
 */
import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { ProjectDialog } from '@/components/projects/ProjectDialog'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { parseHarnessCatalog, setHarnessCatalogForTests } from '@/lib/harnesses'
import {
  SettingsList,
  SettingsPageBody,
  SettingsSection,
} from '@/pages/Configuration/components/primitives'
import { ToolSwitchesRow } from '@/pages/Configuration/tabs/ToolSwitchesRow'
import '@/index.css'

const parameters = new URLSearchParams(location.search)
document.documentElement.dataset.theme = parameters.get('theme') ?? 'dark'
setChatCapabilitiesForTests({
  projects: true,
  chatSettings: true,
  harnesses: true,
})
setHarnessCatalogForTests(
  parseHarnessCatalog({
    harnesses: [
      { id: 'iii', name: 'iii', state: 'ready' },
      {
        id: 'acme',
        name: 'Acme Code',
        state: 'ready',
        capabilities: { tools_off: true },
      },
      { id: 'other', name: 'Other Agent', state: 'ready' },
    ],
  }),
)

function Project({ mode }) {
  const { loaded, projects } = useChatProjects()
  const [open, setOpen] = useState(true)
  return (
    <ProjectDialog
      open={open && loaded}
      onOpenChange={setOpen}
      project={mode === 'edit' ? projects[0] : null}
      projects={projects}
      conversations={[]}
      initialFolders={['/home/demo/fresh']}
    />
  )
}

createRoot(document.getElementById('root')).render(
  <TooltipProvider delay={0}>
    <main className="@container min-h-dvh bg-background text-ink">
      <SettingsPageBody>
        <SettingsSection title="Chat">
          <SettingsList>
            <ToolSwitchesRow />
          </SettingsList>
        </SettingsSection>
      </SettingsPageBody>
      {parameters.has('project') ? (
        <Project mode={parameters.get('project')} />
      ) : null}
    </main>
  </TooltipProvider>,
)
