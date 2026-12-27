import { StrictMode, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { RichComposerFromProps } from '../src/components/chat/composer/tiptap/like-classic/props.fixture'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import '../src/index.css'

const nothing = () => {}

const searchFiles = async (query: string) =>
  ['src/login.ts', 'docs/login-page.md']
    .filter((path) => path.includes(query))
    .map((path) => ({ path, kind: 'file' as const }))

function Page() {
  const [sent, setSent] = useState<{ text: string } | null>(null)
  return (
    <TooltipProvider>
      <main className="mx-auto flex h-dvh max-w-[46rem] flex-col justify-end gap-3 p-3">
        <output data-sent="" className="text-sm break-words text-ink-faint">
          {sent?.text}
        </output>
        <RichComposerFromProps
          model="acme::model-1"
          modelOptions={[{ id: 'acme::model-1', label: 'Acme model 1' }]}
          permissionMode="manual"
          thinkingLevel="default"
          autoFocus
          onModelChange={nothing}
          onThinkingLevelChange={nothing}
          onPermissionModeChange={nothing}
          onSubmit={setSent}
          searchFiles={searchFiles}
        />
      </main>
    </TooltipProvider>
  )
}

createRoot(document.getElementById('root') as HTMLElement).render(
  <StrictMode>
    <Page />
  </StrictMode>,
)
