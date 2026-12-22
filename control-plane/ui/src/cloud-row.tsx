/** What a project has live in iii cloud, under its name: the line, and its two links. */

import { Button } from '@iii-dev/console-ui'
import { ExternalLink, GitBranch, Globe, Laptop, Rocket } from '@iii-workers/icons'
import { type CloudLine, type CloudView, cloudHref, cloudPageContext, type Station } from './cloud-line'
import type { CloudProject } from './types'
import { Age } from './ui'

export interface CloudHandlers {
  /** The address of iii cloud; null while it isn't known. */
  url: string | null
  /** The `iii-cloud` page of this Console, on what it is asked for. */
  onOpenPage: (context: Record<string, unknown>) => void
  /** The person corrects what a project of the machine is linked to. */
  onLinks: (projectId: string) => void
}

function Ring({ s }: { s: Station }) {
  const box = { x: 2, y: 2, width: 32, height: 32, rx: 10 }
  const part = 100 / s.ring.length
  // A number that doesn't fit stands beside the ring, which then says what it counts.
  const Icon = s.inside === 'laptop' ? Laptop : s.inside === 'globe' ? Globe : s.inside.length <= 2 ? null : s.at === 'machine' ? Laptop : s.inside.startsWith('#') ? Rocket : GitBranch
  return (
    <span className="cp-cl-ring" aria-hidden="true">
      {/* lint-allow no-inline-svg: the state of a place drawn as its ring, not an icon */}
      <svg viewBox="0 0 36 36">
        <rect {...box} className={s.dashed ? 'is-dashed' : undefined} />
        {!s.dashed &&
          s.ring.map((step, i) =>
            step === 'none' ? null : (
              <rect key={`${i}-${step}`} {...box} className={`is-${step}`} pathLength={100} strokeDasharray={s.ring.length > 1 ? `${part - 3} ${103 - part}` : undefined} strokeDashoffset={-i * part} />
            ),
          )}
      </svg>
      {Icon ? <Icon size={16} /> : <b>{s.inside}</b>}
    </span>
  )
}

function Track({ kind }: { kind: Station['track'] }) {
  return <i className={`cp-cl-track is-${kind}`} aria-hidden="true" />
}

function Place({ s }: { s: Station }) {
  return (
    <span className={`cp-cl-place is-${s.tone} ${s.loud ? 'is-loud' : ''} ${s.dashed ? 'is-dashed' : ''}`}>
      <Ring s={s} />
      {s.loud ? (
        <span className="cp-cl-words" title={s.detail ? `${s.title}. ${s.detail}` : s.title}>
          <b>{s.title}</b> {s.detail}
        </span>
      ) : (
        s.title && <span className={`cp-cl-n ${s.title.startsWith('#') ? '' : 'is-words'}`}>{s.title}</span>
      )}
    </span>
  )
}

function Stations({ stations }: { stations: Station[] }) {
  return (
    <span className="cp-cl-path">
      {stations.map((s, i) => (
        <span key={s.at} className={`cp-cl-step ${s.loud ? 'is-loud' : ''}`}>
          <Place s={s} />
          {i < stations.length - 1 && <Track kind={s.track} />}
        </span>
      ))}
    </span>
  )
}

function Links({ projectId, project, line, handlers }: { projectId: string; project: CloudProject; line: CloudLine; handlers: CloudHandlers }) {
  const href = cloudHref(handlers.url, project)
  return (
    <span className="cp-cl-links">
      <button type="button" className="cp-cl-link" aria-label={`Details of ${project.name}`} title="Logs, history and actions, in this Console" onClick={() => handlers.onOpenPage(cloudPageContext(projectId, project, line))}>
        Details
      </button>
      {href && (
        <a className="cp-cl-link" href={href} target="_blank" rel="noreferrer" aria-label={`Open ${project.name} in iii cloud`}>
          iii cloud
          <ExternalLink size={16} />
        </a>
      )}
    </span>
  )
}

function Line({ projectId, project, line, named, asOf, handlers }: { projectId: string; project: CloudProject; line: CloudLine; named: boolean; asOf: number | null; handlers: CloudHandlers }) {
  const quiet = line.stations.length === 1 && !line.stations[0]?.loud
  return (
    // biome-ignore lint/a11y/useSemanticElements: a drawing with its sentence for a name, not a form's fieldset
    <div className={`cp-cl ${asOf ? 'is-old' : ''}`} role="group" aria-label={`${named ? `${project.name}: ` : ''}${line.say}${asOf ? " iii cloud didn't answer: this is what it said last." : ''}`}>
      {named && <span className="cp-cl-name">{project.name}</span>}
      <Stations stations={line.stations} />
      {quiet && line.since != null && !asOf && (
        <span className="cp-cl-meta">
          <Age at={line.since} /> ago
        </span>
      )}
      {asOf && (
        <span className="cp-cl-meta">
          iii cloud didn't answer. As of <Age at={asOf} /> ago
        </span>
      )}
      <Links projectId={projectId} project={project} line={line} handlers={handlers} />
    </div>
  )
}

/** One line per project of iii cloud it is linked to; inside the project, the invitation when it is linked to none. */
export function CloudRow({ projectId, view, handlers }: { projectId: string; view: CloudView; handlers: CloudHandlers }) {
  if (view.kind === 'lines')
    return (
      <div className="cp-cl-rows">
        {view.projects.map(({ project, line }) => (
          <Line key={project.id} projectId={projectId} project={project} line={line} named={view.projects.length > 1} asOf={view.asOf} handlers={handlers} />
        ))}
      </div>
    )
  const { title, reason, action, choose } = view.invite
  const here: Station = { at: 'machine', tone: 'ink', loud: false, title: '', detail: '', ring: ['ink'], inside: 'laptop', dashed: false, track: 'dotted' }
  const there: Station = { at: 'live', tone: 'idle', loud: true, title, detail: reason, ring: ['idle'], inside: 'globe', dashed: true, track: 'plain' }
  return (
    <div className="cp-cl-rows">
      {/* biome-ignore lint/a11y/useSemanticElements: a drawing with its sentence for a name, not a form's fieldset */}
      <div className="cp-cl" role="group" aria-label={`${title}${reason ? `. ${reason}` : ''}.`}>
        <Stations stations={[here, there]} />
        <span className="cp-cl-links">
          {choose && (
            <Button size="sm" variant="ghost" onClick={() => handlers.onLinks(projectId)}>
              Choose a project
            </Button>
          )}
          {action && (
            <Button size="sm" variant="secondary" onClick={() => handlers.onOpenPage(action.context)}>
              {action.label}
            </Button>
          )}
        </span>
      </div>
    </div>
  )
}
