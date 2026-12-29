import { Dialog, DialogContent, DialogDescription, DialogTitle } from '@iii-dev/console-ui'
import { DayChart } from './chart'
import { ShareBar } from './share-bar'
import { amount, atLeast, type Bands, cacheHit, chart, kinds, only, percent, type Spent, tokens } from './usage'

/** One model: what it used over the period, day by day and by kind. */
export function ModelDialog({
  report,
  model,
  name,
  bands,
  view,
  turns,
  onClose,
}: {
  report: Spent
  model: string
  name: string
  bands: Bands
  view: 'cost' | 'tokens'
  /** False: nobody counted them. */
  turns: boolean
  onClose: () => void
}) {
  if (!report.models) return null
  const used = only(report.models, (other) => other === model)
  const count = tokens(used)
  const all = tokens(report.models)
  // A cost nobody reported isn't zero: its days are drawn as tokens.
  const priced = used.cost_usd > 0
  const seen = priced ? view : 'tokens'
  const drawn = chart({ ...report, models: used }, seen, bands)
  const hit = cacheHit(used)
  const facts: [string, string][] = [
    ['Cost', atLeast(used.cost_usd, 'cost', used.complete)],
    ['Tokens', atLeast(count, 'tokens', used.complete)],
  ]
  if (turns) facts.push(['Turns', amount(used.turns, 'calls')])
  if (priced && count > 0) {
    const each = amount((used.cost_usd / count) * 1_000_000, 'cost')
    facts.push(['Per 1M tokens', used.complete ? each : `about ${each}`])
  }
  if (hit !== null) facts.push(['Input from cache', percent(hit)])
  return (
    <Dialog open onOpenChange={(open) => (open ? undefined : onClose())}>
      <DialogContent className="usage-ui-model">
        <DialogTitle>{name}</DialogTitle>
        <DialogDescription>
          {report.from} to {report.to}
          {all > 0 ? `, ${percent(count / all)} of all tokens` : null}
        </DialogDescription>
        <dl className="usage-ui-facts">
          {facts.map(([label, value]) => (
            <div key={label}>
              <dt>{label}</dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>
        {drawn ? <DayChart chart={drawn} view={seen} /> : null}
        <ShareBar label="Tokens by kind" parts={kinds(used)} />
      </DialogContent>
    </Dialog>
  )
}
