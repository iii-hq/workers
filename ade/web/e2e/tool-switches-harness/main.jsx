/*
 * The real Settings › Chat › Skills and servers over an in-memory engine
 * (./mock-iii.js). No socket, no live engine.
 */
import { createRoot } from 'react-dom/client'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  SettingsList,
  SettingsPageBody,
  SettingsSection,
} from '@/pages/Configuration/components/primitives'
import { ToolSwitchesRow } from '@/pages/Configuration/tabs/ToolSwitchesRow'
import '@/index.css'

document.documentElement.dataset.theme =
  new URLSearchParams(location.search).get('theme') ?? 'dark'
setChatCapabilitiesForTests({ projects: true, chatSettings: true })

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
    </main>
  </TooltipProvider>,
)
