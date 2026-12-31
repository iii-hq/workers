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
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  TableViewport,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useState } from 'react'
import { type Exported, type Format, fileName, fileText, weekRows } from './exported'
import { atLeast, shown } from './usage'

const WEEKS = [4, 12, 52] as const
type Weeks = (typeof WEEKS)[number]

/**
 * Says what is in an export, shows the file itself when asked, and saves it.
 * The shown file and the saved one are the same text of the same answer.
 */
export function ExportDialog({ host, onClose }: { host: Host; onClose: () => void }) {
  const [weeks, setWeeks] = useState<Weeks>(4)
  const [byDay, setByDay] = useState(false)
  const [format, setFormat] = useState<Format>('json')
  const [open, setOpen] = useState(false)
  const [exported, setExported] = useState<Exported | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    let gone = false
    setExported(null)
    setError(null)
    host.iii
      .call('usage::export', { weeks, by_day: byDay })
      .then((answer) => {
        if (!gone) setExported(answer as Exported)
      })
      .catch((why) => {
        if (!gone) setError(errorMessage(why))
      })
    return () => {
      gone = true
    }
  }, [host, weeks, byDay])

  const text = exported ? fileText(exported, format) : ''

  const save = () => {
    if (!exported) return
    const type = format === 'json' ? 'application/json' : 'text/csv'
    const url = URL.createObjectURL(new Blob([text], { type }))
    const link = document.createElement('a')
    link.href = url
    link.download = fileName(exported, format)
    link.click()
    // Later: Safari may not have read it yet.
    setTimeout(() => URL.revokeObjectURL(url), 30_000)
  }

  return (
    <Dialog open onOpenChange={(next) => (next ? undefined : onClose())}>
      <DialogContent className="usage-ui-export">
        <DialogTitle>Export for an estimate</DialogTitle>
        <DialogDescription>
          Tokens and cost of finished weeks, rounded, to hand to somebody who works out how many subscriptions or seats your
          team needs. The sums of everybody who uses this engine. Nothing is sent: you save the file and pass it on yourself.
        </DialogDescription>
        <div className="usage-ui-choices">
          <SegmentedControl
            aria-label="Weeks"
            variant="radio"
            value={String(weeks)}
            options={WEEKS.map((count) => ({ value: String(count), label: `${count} weeks` }))}
            onChange={(next) => setWeeks(Number(next) as Weeks)}
          />
          <SegmentedControl
            aria-label="Kind of file"
            variant="radio"
            value={format}
            options={[
              { value: 'json', label: 'JSON' },
              { value: 'csv', label: 'CSV' },
            ]}
            onChange={setFormat}
          />
        </div>
        <Checkbox
          checked={byDay}
          onChange={(event) => setByDay(event.target.checked)}
          label="Each day too. Shows on which days you worked."
        />
        {error ? <StatusPanel variant="alert" headline="The export didn't work" detail={shown(error)} /> : null}
        {open ? (
          <pre className="usage-ui-file" aria-label="The file" aria-busy={!exported && !error}>
            {text}
          </pre>
        ) : (
          <TableViewport className="usage-ui-weeks" aria-busy={!exported && !error}>
            <Table density="compact" className="usage-ui-table">
              <TableHeader>
                <TableRow>
                  <TableHead>Week from</TableHead>
                  <TableHead className="usage-ui-number">Tokens</TableHead>
                  <TableHead className="usage-ui-number">Cost</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {(exported ? weekRows(exported) : []).map((row) => (
                  <TableRow key={row.week}>
                    <TableCell>{row.from}</TableCell>
                    <TableCell className="usage-ui-number">
                      {row.missing ? 'Not counted' : atLeast(row.tokens, 'tokens', row.complete)}
                    </TableCell>
                    <TableCell className="usage-ui-number">
                      {row.missing ? '' : atLeast(row.cost, 'cost', row.complete)}
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </TableViewport>
        )}
        <p className="usage-ui-note">
          The file has {byDay ? 'each day' : 'each week'} by provider and model
          {format === 'json' ? ", the sum of each week's busiest day, and how to read it" : ''}. ≥ means at least: a day
          wasn't counted, or something wasn't reported, such as Codex's cost. The cost is at the prices of the providers'
          APIs, and work outside iii isn't in it.
        </p>
        <div className="usage-ui-choices">
          <Button variant="secondary" onClick={() => setOpen(!open)}>
            {open ? 'Show the weeks' : 'Show the file'}
          </Button>
          <Button disabled={!exported} onClick={save}>
            Save the file
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}
