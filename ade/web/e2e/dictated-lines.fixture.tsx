import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { RichComposerFromProps } from '../src/components/chat/composer/tiptap/like-classic/props.fixture'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import '../src/index.css'

const nothing = () => {}
const file = {
  id: 'a',
  name: 'plan.txt',
  type: 'text/plain',
  size: 1,
  offset: 4,
}
const query = new URLSearchParams(location.search)

function Page() {
  const [text, setText] = useState('')
  return (
    <TooltipProvider>
      <output data-draft="">{JSON.stringify(text)}</output>
      <RichComposerFromProps
        model="acme::model-1"
        modelOptions={[{ id: 'acme::model-1', label: 'Acme model 1' }]}
        initialText={query.get('draft') ?? undefined}
        initialAttachments={query.has('file') ? [file] : undefined}
        permissionMode="manual"
        thinkingLevel="default"
        autoFocus
        onModelChange={nothing}
        onThinkingLevelChange={nothing}
        onPermissionModeChange={nothing}
        onTextChange={setText}
        onSubmit={() => setText('sent')}
      />
    </TooltipProvider>
  )
}

createRoot(document.getElementById('root') as HTMLElement).render(<Page />)
