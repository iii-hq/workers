import { ChevronDown } from '@iii-workers/icons'
import type { CSSProperties } from 'react'
import { createRoot } from 'react-dom/client'
import { Composer } from '../src/components/chat/Composer'
import { HarnessPicker } from '../src/components/chat/HarnessPicker'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import { Button } from '../src/components/ui/Button'
import { BUILT_IN_CATALOG } from '../src/lib/harnesses'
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
  showComposer: (width: number) =>
    root.render(
      <TooltipProvider>
        <div
          className="conversation-surface w-(--fixture-width)"
          style={{ '--fixture-width': `${width}px` } as CSSProperties}
        >
          <StartedChat />
        </div>
      </TooltipProvider>,
    ),
})
