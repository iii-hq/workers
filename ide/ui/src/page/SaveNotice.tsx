import { Button, Panel } from '@iii-dev/console-ui'
import { formatBytes } from '@iii-dev/console-ui/format'
import { CircleAlert, Download } from '@iii-workers/icons'
import type { SaveState } from './save-file'

/** How far a large download is, or why there is none. */
export function SaveNotice({ state, onDismiss }: { state: SaveState; onDismiss: () => void }) {
  const failed = state.phase === 'failed'
  return (
    <Panel className={`shui-review-notice${failed ? ' warn' : ''}`} role={failed ? 'alert' : 'status'}>
      <span className="shui-review-notice-icon" aria-hidden="true">
        {failed ? <CircleAlert /> : <Download />}
      </span>
      <span className="shui-review-notice-copy">
        <span className="shui-review-notice-title">
          {failed ? `${state.name} could not be downloaded` : `Downloading ${state.name}`}
        </span>
        <span className="shui-review-notice-detail">
          {failed ? state.message : state.total > 0 ? `${formatBytes(state.received)} of ${formatBytes(state.total)}` : 'Starting…'}
        </span>
      </span>
      <span className="shui-review-notice-actions">
        <Button type="button" variant="ghost" size="sm" onClick={onDismiss}>
          {failed ? 'Dismiss' : 'Cancel'}
        </Button>
      </span>
    </Panel>
  )
}
