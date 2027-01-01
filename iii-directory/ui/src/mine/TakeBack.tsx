import { Button, ConfirmDialog, type Host } from '@iii-dev/console-ui'
import { formatDateTime } from '@iii-dev/console-ui/format'
import { useState } from 'react'
import { previous, restoreBrowser } from './browser-changes'
import type { MineListing } from './MineView'
import { LeftOut } from './parts'
import { problem, type Result } from './setup'

export function Outcome({ taken, left, back, reload }: Result & { back: boolean; reload: boolean }) {
  return (
    <>
      <div role="status" className="dir-ui-kit-notice">
        {back ? 'Took back' : 'Took over'} {taken} {taken === 1 ? 'item' : 'items'}.
        {reload && (
          <div className="dir-mine-actions">
            Reload to see the browser settings.
            <Button variant="secondary" size="sm" onClick={() => window.location.reload()}>
              Reload
            </Button>
          </div>
        )}
      </div>
      <LeftOut lines={left} />
    </>
  )
}

/** What to undo: the browser's part, the worker's, or both when they came from the same file. */
function last(wayBack: MineListing['way_back']) {
  const saved = previous()
  // Another tab took over a later file: that one goes first.
  const browser = saved && (!wayBack || saved.worker === null || saved.worker === wayBack.id) ? saved : null
  return { browser, worker: browser?.worker === null ? undefined : wayBack }
}

export function TakeBack({
  host,
  wayBack,
  finish,
}: {
  host: Host
  wayBack: MineListing['way_back']
  finish: (result: Result, reload: boolean) => void
}) {
  const [open, setOpen] = useState(false)
  const shown = last(wayBack)
  if (!shown.browser && !shown.worker) return null
  async function back() {
    const { browser, worker } = last(wayBack)
    try {
      const result = worker
        ? await host.iii.call<Result>('directory::mine::back', { id: worker.id })
        : { taken: 0, left: [] }
      const reload = !!browser && restoreBrowser(browser, result)
      finish(result, reload)
    } catch (e) {
      throw new Error(problem(e))
    }
  }
  return (
    <>
      <Button variant="secondary" size="sm" onClick={() => setOpen(true)}>
        Take it back
      </Button>
      <ConfirmDialog
        open={open}
        onOpenChange={setOpen}
        title="Take it back?"
        description={`iii will put back what the file${shown.worker ? ` you took over on ${formatDateTime(shown.worker.at)}` : ''} replaced and remove what it added. Anything you changed since stays as it is.`}
        confirmLabel="Take it back"
        busyLabel="Taking it back…"
        tone="danger"
        onConfirm={back}
      />
    </>
  )
}
