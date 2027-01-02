/**
 * Injected call-card view for `directory::search_functions`: the compact
 * candidate results, on the shared card chrome.
 */

import {
  ActionLine,
  Badge,
  Card,
  Chip,
  EmptyState,
  Eyebrow,
  type FunctionCallMessage,
  type FunctionCallRenderer,
  MetaRow,
  TerminalCommandLine,
} from '@iii-dev/console-ui'
import { BookOpen, ChevronRight, Dot, SquareFunction, Zap } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { directoryRowSummary } from '../function-call/words'
import { kv } from '../lib/widgets'
import {
  type DiscoverCandidateView,
  type DiscoverInstallableView,
  type DiscoverSkillView,
  type DiscoverObserverView,
  type DiscoverView,
  discoverCapabilities,
  functionCount,
  isErrorOutput,
  parseDiscoverResponse,
} from './search'

function SectionHead({ children, count }: { children: ReactNode; count: number }) {
  return (
    <div className="dir-ui-search-head">
      <Eyebrow>{children}</Eyebrow>
      <span className="dir-ui-search-count">{count}</span>
    </div>
  )
}

/** One compact function candidate: id first, slim description on demand. */
function CandidateBlock({ candidate }: { candidate: DiscoverCandidateView }) {
  return (
    <details className="dir-ui-search-fn">
      <summary>
        <ChevronRight aria-hidden className="dir-ui-search-caret" />
        <SquareFunction aria-hidden className="dir-ui-search-sym" />
        <span className="dir-ui-search-fn-id">{candidate.function_id}</span>
      </summary>
      {candidate.description.length > 0 ? <div className="dir-ui-search-desc">{candidate.description}</div> : null}
    </details>
  )
}

/** One installable registry worker: header names it as NOT installed, a
 * description line, its matched candidates, and the exact install call. */
function InstallableSection({ worker }: { worker: DiscoverInstallableView }) {
  return (
    <section>
      <SectionHead count={worker.functions.length}>
        registry · {worker.name}
        {worker.version ? ` @ ${worker.version}` : ''}
        <Chip className="dir-ui-search-tag">not installed</Chip>
      </SectionHead>
      {worker.description.length > 0 ? <div className="dir-ui-search-desc">{worker.description}</div> : null}
      {worker.functions.map((fn) => (
        <ActionLine key={fn.function_id} icon={<SquareFunction />} tone="ink">
          <span className="dir-ui-search-fn-id">{fn.function_id}</span>
          {fn.description.length > 0 ? <span className="dir-ui-search-fn-desc">{fn.description}</span> : null}
        </ActionLine>
      ))}
      <TerminalCommandLine command={`compose::add { "worker": "${worker.name}" }`} copy className="dir-ui-search-cmd" />
    </section>
  )
}

/** One installed skill document: id (pass to `directory::skills::get`),
 * title, and its slim description. It documents a how-to, not a callable. */
function SkillBlock({ skill }: { skill: DiscoverSkillView }) {
  return (
    <details className="dir-ui-search-fn">
      <summary>
        <ChevronRight aria-hidden className="dir-ui-search-caret" />
        <BookOpen aria-hidden className="dir-ui-search-sym" />
        <span className="dir-ui-search-fn-id">{skill.id}</span>
        {skill.title && skill.title !== skill.id ? (
          <span className="dir-ui-search-fn-desc">{skill.title}</span>
        ) : null}
      </summary>
      {skill.description.length > 0 ? <div className="dir-ui-search-desc">{skill.description}</div> : null}
      <TerminalCommandLine command={`directory::skills::get { "id": "${skill.id}" }`} copy className="dir-ui-search-cmd" />
    </details>
  )
}

/** One observer: the function it observes, the target it runs (and the
 * observing worker), and its args and filters. The target is inspectable
 * with `engine::functions::info`. */
function ObserverBlock({ observer }: { observer: DiscoverObserverView }) {
  const args = JSON.stringify(observer.args)
  const filters = JSON.stringify(observer.filters)
  return (
    <details className="dir-ui-search-fn">
      <summary>
        <ChevronRight aria-hidden className="dir-ui-search-caret" />
        <Zap aria-hidden className="dir-ui-search-sym" />
        <span className="dir-ui-search-fn-id">{observer.functionId}</span>
        <span className="dir-ui-search-fn-desc">
          → {observer.target}
          {observer.workerName ? ` · ${observer.workerName}` : ''}
        </span>
      </summary>
      {args !== '{}' ? <div className="dir-ui-search-desc">args {args}</div> : null}
      {filters !== '{}' ? <div className="dir-ui-search-desc">filters {filters}</div> : null}
      <TerminalCommandLine command={`engine::functions::info { "function_id": "${observer.target}" }`} copy className="dir-ui-search-cmd" />
    </details>
  )
}

function GuidanceDetails({ guidance }: { guidance: string }) {
  return (
    <details className="dir-ui-search-guidance">
      <summary>
        <ChevronRight aria-hidden className="dir-ui-search-caret" />
        guidance sent to the model
      </summary>
      <p>{guidance}</p>
    </details>
  )
}

export function DiscoverCard({ capabilities, view }: { capabilities: string[]; view: DiscoverView }) {
  const empty =
    view.workers.length === 0 &&
    view.installable.length === 0 &&
    view.skills.length === 0 &&
    view.observers.length === 0
  return (
    <Card>
      <MetaRow
        items={kv([
          ['workers', view.workers.length],
          ['functions', functionCount(view)],
          ['installable', view.installable.length > 0 && view.installable.length],
          ['skills', view.skills.length > 0 && view.skills.length],
          ['observers', view.observers.length > 0 && view.observers.length],
          ['latency', `${Math.round(view.latency_ms)}ms`],
        ])}
      >
        <Badge variant="accent">{view.searchMode ?? 'search'}</Badge>
      </MetaRow>
      {capabilities.length > 0 ? (
        <section aria-label="capabilities">
          <SectionHead count={capabilities.length}>capabilities</SectionHead>
          {capabilities.map((capability, index) => (
            <ActionLine key={`${index}:${capability}`} icon={<Dot />} tone="ink">
              {capability}
            </ActionLine>
          ))}
        </section>
      ) : null}
      {empty ? (
        <EmptyState title="No candidates returned" description={view.guidance} />
      ) : (
        <>
          {view.workers.map((worker) => (
            <section key={worker.worker}>
              <SectionHead count={worker.functions.length}>worker · {worker.worker}</SectionHead>
              {worker.functions.map((candidate) => (
                <CandidateBlock candidate={candidate} key={candidate.function_id} />
              ))}
            </section>
          ))}
          {view.installable.map((worker) => (
            <InstallableSection key={worker.name} worker={worker} />
          ))}
          {view.skills.length > 0 ? (
            <section aria-label="skills">
              <SectionHead count={view.skills.length}>installed skills</SectionHead>
              {view.skills.map((skill) => (
                <SkillBlock key={skill.id} skill={skill} />
              ))}
            </section>
          ) : null}
          {view.observers.length > 0 ? (
            <section aria-label="observers">
              <SectionHead count={view.observers.length}>observers</SectionHead>
              {view.observers.map((observer) => (
                <ObserverBlock key={observer.id} observer={observer} />
              ))}
            </section>
          ) : null}
          <GuidanceDetails guidance={view.guidance} />
        </>
      )}
    </Card>
  )
}

export function createSearchCallRenderer(): FunctionCallRenderer {
  return {
    id: 'iii-directory/page.js#search',
    isMatch: (functionId) => functionId === 'directory::search_functions',
    tryRender: (message: FunctionCallMessage) => {
      if (message.pendingApproval) return null
      if (isErrorOutput(message.output)) return null
      const view = parseDiscoverResponse(message.output)
      if (!view) return null
      return <DiscoverCard capabilities={discoverCapabilities(message.input)} view={view} />
    },
    rowSummary: directoryRowSummary,
  }
}
