import { createRoot } from 'react-dom/client'
import { Composer } from '../src/components/chat/Composer'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import '../src/index.css'

const noop = () => {}
const MODEL = 'anthropic::claude-sonnet-5-6'

/** A started chat's composer with everything it can hold in its own line. */
function StartedChat() {
  return (
    <Composer
      model={MODEL}
      modelOptions={[{ id: MODEL, label: 'Claude Sonnet 5.6' }]}
      permissionMode="manual"
      thinkingLevel="default"
      showWorkingDir
      workingDir="/work/repo"
      folderRow={false}
      showMemoryBank
      memoryBank={null}
      onMemoryBankChange={noop}
      composerControls={
        <button type="button" className="flex items-center gap-1 px-2">
          <span aria-hidden>⚖</span>
          <span className="composer-fold-label">Decision model</span>
        </button>
      }
      onWorkingDirChange={noop}
      onModelChange={noop}
      onThinkingLevelChange={noop}
      onPermissionModeChange={noop}
      onSubmit={noop}
    />
  )
}

const root = createRoot(document.getElementById('root') as HTMLElement)
Object.assign(window, {
  showComposer: (width: number) =>
    root.render(
      <TooltipProvider>
        <div className="conversation-surface" style={{ width }}>
          <StartedChat />
        </div>
      </TooltipProvider>,
    ),
})
