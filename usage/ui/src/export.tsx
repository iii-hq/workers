import {
  Button,
  Checkbox,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  type Host,
  SegmentedControl,
  StatusPanel,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useState } from 'react'
import { type Exported, fileName, shown } from './usage'

const WEEKS = [4, 12, 52] as const
type Weeks = (typeof WEEKS)[number]

/**
 * Shows an export and saves it. The text on the page is the text in the file:
 * both are the one answer, made into text once.
 */
export function ExportDialog({ host, onClose }: { host: Host; onClose: () => void }) {
  const [weeks, setWeeks] = useState<Weeks>(4)
  const [byDay, setByDay] = useState(false)
  const [file, setFile] = useState<{ name: string; text: string } | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    let gone = false
    setFile(null)
    setError(null)
    host.iii
      .call('usage::export', { weeks, by_day: byDay })
      .then((answer) => {
        if (!gone) setFile({ name: fileName(answer as Exported), text: `${JSON.stringify(answer, null, 2)}\n` })
      })
      .catch((why) => {
        if (!gone) setError(errorMessage(why))
      })
    return () => {
      gone = true
    }
  }, [host, weeks, byDay])

  const save = () => {
    if (!file) return
    const url = URL.createObjectURL(new Blob([file.text], { type: 'application/json' }))
    const link = document.createElement('a')
    link.href = url
    link.download = file.name
    link.click()
    // Later: Safari may not have read it yet.
    setTimeout(() => URL.revokeObjectURL(url), 30_000)
  }

  return (
    <Dialog open onOpenChange={(open) => (open ? undefined : onClose())}>
      <DialogContent className="usage-ui-export">
        <DialogTitle>Export for an estimate</DialogTitle>
        <DialogDescription>
          Tokens and cost of finished weeks, rounded, to hand to somebody who works out how many
          subscriptions or seats your team needs. The sums of everybody who uses this engine. Nothing is sent: you save the file and pass it on yourself.
        </DialogDescription>
        <SegmentedControl
          aria-label="Weeks"
          variant="radio"
          value={String(weeks)}
          options={WEEKS.map((count) => ({ value: String(count), label: `${count} weeks` }))}
          onChange={(next) => setWeeks(Number(next) as Weeks)}
        />
        <Checkbox
          checked={byDay}
          onChange={(event) => setByDay(event.target.checked)}
          label="Each day too. Shows on which days you worked."
        />
        {error ? <StatusPanel variant="alert" headline="The export didn't work" detail={shown(error)} /> : null}
        <pre className="usage-ui-file" aria-label="The file" aria-busy={!file && !error}>
          {file?.text}
        </pre>
        <div className="usage-ui-choices">
          <Button variant="secondary" onClick={onClose}>
            Close
          </Button>
          <Button disabled={!file} onClick={save}>
            Save the file
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}
