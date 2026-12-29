import { createRoot } from 'react-dom/client'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { RegistryAgentsSection } from '@/pages/Configuration/tabs/RegistryAgentsSection'
import '@/index.css'

createRoot(document.getElementById('root')).render(
  <TooltipProvider>
    <RegistryAgentsSection onChanged={() => {}} onSignIn={() => {}} />
  </TooltipProvider>,
)
