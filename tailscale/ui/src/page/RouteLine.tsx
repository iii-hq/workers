import { Badge } from '@iii-dev/console-ui'
import { ArrowRight, CircleHelp, Globe, Lock, Network, Shield } from '@iii-workers/icons'
import { routeLine, type RouteLineInput } from '../lib/route-line'

export function RouteHeadings() {
  return (
    <div className="ts-line ts-line-headings" aria-hidden="true">
      <span>From</span>
      <span className="ts-line-route">Route</span>
      <span className="ts-line-node">Exit node</span>
      <span className="ts-line-result">Result</span>
    </div>
  )
}

function ExitNode({ name, label }: { name: string; label: string | null }) {
  const used = label === 'in use'
  return (
    <div className="ts-line-node" data-used={used}>
      <span className="ts-line-device">
        <Network size={16} />
        <span>{name}{label && <span className="ts-line-label">{label}</span>}</span>
      </span>
      {used && (
        <span className="ts-line-end" title="Internet">
          <ArrowRight size={16} />
          <Globe size={16} />
        </span>
      )}
    </div>
  )
}

/** The order here is the stylesheet's: each part names its column, and a part left of the one before it starts a row. */
export function RouteLine({ route, expanded }: { route: RouteLineInput; expanded: boolean }) {
  const line = routeLine(route, expanded)
  const [next, ...rest] = line.nodes.slice(line.main + 1)
  return (
    <div className="ts-line-summary">
      <div className="ts-line" role="img" aria-label={line.sentence}>
        {line.nodes.slice(0, line.main).map((node) => <ExitNode key={node.name} {...node} />)}
        <span className="ts-line-from"><CircleHelp size={16} />Unknown</span>
        <span className="ts-line-route ts-line-name">{line.name}</span>
        {line.nodes.slice(line.main, line.main + 1).map((node) => <ExitNode key={node.name} {...node} />)}
        <span className="ts-line-result">
          <Badge variant={line.result === 'Up' ? 'ok' : line.result === 'Down' ? 'alert' : 'default'}>{line.result}</Badge>
        </span>
        {(line.locked || line.confined) && (
          <span className="ts-line-route ts-line-marks">
            {line.locked && <span className="ts-line-mark"><Lock size={16} />Locked</span>}
            {line.confined && <span className="ts-line-mark"><Shield size={16} />Confined</span>}
          </span>
        )}
        {next && <ExitNode {...next} />}
        {line.detail && <span className="ts-line-result ts-line-detail">{line.detail}</span>}
        {rest.map((node) => <ExitNode key={node.name} {...node} />)}
        {line.more > 0 && <span className="ts-line-node ts-line-more">+{line.more} more</span>}
      </div>
      {line.reason && <p className="ts-line-reason">{line.reason}</p>}
      {line.note && <p className="ts-line-note">{line.note}</p>}
    </div>
  )
}
