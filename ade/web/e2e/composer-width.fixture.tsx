import { ChevronDown } from '@iii-workers/icons'
import type { CSSProperties } from 'react'
import { createRoot } from 'react-dom/client'
import { Composer } from '../src/components/chat/Composer'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import { Button } from '../src/components/ui/Button'
import '../src/index.css'

const noop = () => {}
const MODEL = 'anthropic::claude-sonnet-5-6'

/** A started chat's composer; `full`: with all it can have changed, by name. */
function StartedChat({ full }: { full: boolean }) {
  return (
    <Composer
      model={MODEL}
      modelOptions={[{ id: MODEL, label: 'Claude Sonnet 5.6' }]}
      permissionMode={full ? 'auto' : 'manual'}
      thinkingLevel="default"
      showWorkingDir
      workingDir="/work/repo"
      folderRow={false}
      showMemoryBank
      memoryBank={full ? 'personal' : null}
      onMemoryBankChange={noop}
      composerControls={
        // As the judge worker draws it (`judge/ui/src/session`).
        <Button variant="quiet" className="judge-ui-session-trigger">
          <span aria-hidden>⚖</span>
          <span className="judge-ui-session-trigger-label">Decision model</span>
          <ChevronDown aria-hidden />
        </Button>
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
  showComposer: (width: number, full = false) =>
    root.render(
      <TooltipProvider>
        <div
          className="conversation-surface w-(--fixture-width)"
          style={{ '--fixture-width': `${width}px` } as CSSProperties}
        >
          <StartedChat full={full} />
        </div>
      </TooltipProvider>,
    ),
})
