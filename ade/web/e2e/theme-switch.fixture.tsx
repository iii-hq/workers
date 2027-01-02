import { createRoot } from 'react-dom/client'
import { Button } from '../src/components/shadcn/button'
import { Input } from '../src/components/shadcn/input'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import { ThemeSwitch } from '../src/components/ui/ThemeSwitch'
import {
  applyThemePreference,
  readThemePreference,
  useThemePreference,
} from '../src/hooks/use-theme'
import { startAppearance, writeAppearance } from '../src/lib/appearance-prefs'
import { AppearanceRows } from '../src/pages/Configuration/tabs/AppearanceRows'
import '../src/index.css'

function Settings() {
  const [preference, setPreference] = useThemePreference()
  return (
    <div className="flex min-h-screen bg-background text-foreground">
      <nav className="flex w-52 flex-col gap-1 border-r border-sidebar-border bg-sidebar p-3">
        <Input placeholder="Search settings" />
        <Button variant="secondary">General</Button>
        <Button variant="ghost">Engines</Button>
      </nav>
      <main className="flex min-w-0 flex-1 flex-col items-start gap-4 p-6">
        <ThemeSwitch value={preference} onChange={setPreference} />
        <ul className="w-full list-none">
          <AppearanceRows />
        </ul>
        <div className="flex gap-2">
          <Button>Save</Button>
          <Button variant="outline">Make a theme</Button>
          <Button variant="outline">Add from a file</Button>
        </div>
      </main>
    </div>
  )
}

applyThemePreference(readThemePreference())
startAppearance()
Object.assign(window, { applyThemePreference, writeAppearance })
createRoot(document.getElementById('root') as HTMLElement).render(
  <TooltipProvider>
    <Settings />
  </TooltipProvider>,
)
