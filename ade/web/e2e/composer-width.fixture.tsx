import { createRoot } from 'react-dom/client'
import { Composer } from '../src/components/chat/Composer'
import { HarnessPicker } from '../src/components/chat/HarnessPicker'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import { BUILT_IN_CATALOG } from '../src/lib/harnesses'
import '../src/index.css'

const noop = () => {}
const MODEL = 'anthropic::claude-sonnet-5-6'

/** A started chat's composer with everything it can hold in its own line. */
function StartedChat({ inPane }: { inPane: boolean }) {
  return (
    <Composer
      model={MODEL}
      modelOptions={[{ id: MODEL, label: 'Claude Sonnet 5.6' }]}
      permissionMode="manual"
      thinkingLevel="default"
      showWorkingDir
      workingDir="/work/repo"
      folderRow={false}
      folderButton
      folderInPane={inPane}
      harnessPicker={
        <HarnessPicker
          catalog={BUILT_IN_CATALOG}
          value={BUILT_IN_CATALOG.default}
          locked={false}
          onChange={noop}
        />
      }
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
  showComposer: (width: number, inPane: boolean) =>
    root.render(
      <TooltipProvider>
        <div className="conversation-surface" style={{ width }}>
          <StartedChat inPane={inPane} />
        </div>
      </TooltipProvider>,
    ),
})
