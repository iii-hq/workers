/**
 * Injected function-call renderer for the `directory::*` family —
 * moved out of the console SPA (formerly
 * ade/web/src/components/chat/directory/) into the worker's own
 * injected UI, so the rendering ships and versions with the worker.
 *
 * Matches only the ids in `DIRECTORY_FUNCTION_IDS`. Error outputs and
 * pending-approval messages return null so the console's default cards
 * (error chips, approval bar, JSON panes) keep handling them — injected
 * renderers should stay narrow.
 */

import type {
  FunctionCallMessage,
  FunctionCallRenderer,
  Host,
} from '@iii-dev/console-ui'
import { isErrorOutput, unwrapEnvelope } from '../lib/envelope'
import { AgentsFunctionsView, AgentsGetView, AgentsListView, AgentsUpdateView } from './AgentsViews'
import { SkillsDownloadView } from './DownloadView'
import { KitApplyPreview, KitApplyView, KitListView, KitPlanView, KitUpdatesView } from './KitsViews'
import { isDirectoryFunction } from './parsers'
import {
  SystemPromptsGetView,
  SystemPromptsListView,
} from './SystemPromptsViews'
import {
  RegistryWorkerInfoView,
  RegistryWorkersListView,
} from './RegistryViews'
import { SkillsGetView, SkillsIndexView, SkillsListView } from './SkillsViews'
import { SkillsUpdateView, SystemPromptsUpdateView } from './UpdateViews'
import { directoryRowSummary, WORDS_ONLY_IDS } from './words'

function FunctionIdLabel({ functionId }: { functionId: string }) {
  const ns = functionId.startsWith('directory::') ? 'directory::' : ''
  return (
    <>
      {ns ? <span style={{ color: 'var(--color-ink-faint)' }}>{ns}</span> : null}
      <span style={{ color: 'var(--color-ink)', fontWeight: ns ? 500 : undefined }}>{functionId.slice(ns.length)}</span>
    </>
  )
}

function render(
  message: FunctionCallMessage,
  running: boolean,
  host?: Host,
): React.ReactNode | null {
  if (!isDirectoryFunction(message.functionId)) return null
  if (message.pendingApproval) return null

  const input = unwrapEnvelope(message.input)
  // Error outputs fall through to the console's default error cards.
  if (!running && message.output != null && isErrorOutput(message.output)) {
    return null
  }
  const output =
    message.output != null ? unwrapEnvelope(message.output) : undefined

  switch (message.functionId) {
    case 'directory::skills::list':
      return <SkillsListView input={input} output={output} running={running} />
    case 'directory::skills::get':
      return <SkillsGetView input={input} output={output} running={running} />
    case 'directory::skills::index':
      return <SkillsIndexView input={input} output={output} running={running} />
    case 'directory::skills::download':
    case 'directory::skills::download_from_registry':
    case 'directory::skills::download_from_repo':
      return (
        <SkillsDownloadView input={input} output={output} running={running} />
      )
    case 'directory::skills::update':
      return (
        <SkillsUpdateView input={input} output={output} running={running} />
      )
    /* create's wire shapes ({id, content} → {id, title, bytes, modified_at})
       are identical to update's, so the update view fits. */
    case 'directory::skills::create':
      return (
        <SkillsUpdateView
          input={input}
          output={output}
          running={running}
          verb="created"
        />
      )
    case 'directory::system-prompts::list':
      return (
        <SystemPromptsListView
          input={input}
          output={output}
          running={running}
        />
      )
    case 'directory::system-prompts::get':
      return (
        <SystemPromptsGetView input={input} output={output} running={running} />
      )
    case 'directory::system-prompts::update':
      return (
        <SystemPromptsUpdateView
          input={input}
          output={output}
          running={running}
        />
      )
    /* create's wire shapes ({name, content} → {name, description, bytes,
       modified_at}) are identical to update's, so the update view fits. */
    case 'directory::system-prompts::create':
      return (
        <SystemPromptsUpdateView
          input={input}
          output={output}
          running={running}
          verb="created"
        />
      )
    case 'directory::agents::list':
      return <AgentsListView input={input} output={output} running={running} />
    case 'directory::agents::get':
      return <AgentsGetView input={input} output={output} running={running} />
    case 'directory::agents::update':
      return (
        <AgentsUpdateView input={input} output={output} running={running} />
      )
    /* create's wire shapes ({id, content} → {id, name, description, logo,
       bytes, modified_at}) are identical to update's, so the update view fits. */
    case 'directory::agents::create':
      return (
        <AgentsUpdateView
          input={input}
          output={output}
          running={running}
          verb="created"
        />
      )
    case 'directory::agents::functions::add':
      return <AgentsFunctionsView input={input} output={output} running={running} verb="add" />
    case 'directory::agents::functions::remove':
      return <AgentsFunctionsView input={input} output={output} running={running} verb="remove" />
    case 'directory::registry::workers::list':
      return (
        <RegistryWorkersListView
          input={input}
          output={output}
          running={running}
        />
      )
    case 'directory::registry::workers::info':
      return (
        <RegistryWorkerInfoView
          input={input}
          output={output}
          running={running}
        />
      )
    case 'directory::download-kit':
    case 'directory::kits::plan-update':
    case 'directory::kits::remove':
      return <KitPlanView input={input} output={output} running={running} host={host} />
    case 'directory::kits::apply':
      return <KitApplyView input={input} output={output} running={running} host={host} />
    case 'directory::kits::check-updates':
      return <KitUpdatesView input={input} output={output} running={running} host={host} />
    case 'directory::kits::list':
      return <KitListView host={host} input={input} output={output} running={running} />
    default:
      return null
  }
}

/**
 * Pending harness approval. Only `directory::kits::apply` has a preview of
 * its own: the plan it would execute, so approve/deny is informed.
 * Everything else keeps the console's default request-JSON pane.
 */
export function renderPreview(message: FunctionCallMessage, host?: Host): React.ReactNode | null {
  if (message.functionId !== 'directory::kits::apply') return null
  return <KitApplyPreview input={unwrapEnvelope(message.input)} host={host} />
}

export function createDirectoryCallRenderer(host?: Host): FunctionCallRenderer {
  return {
    id: 'iii-directory/page.js#directory',
    isMatch: isDirectoryFunction,
    tryRender: (message) => render(message, !!message.running, host),
    tryRenderRunning: (message) => render(message, true, host),
    tryRenderPreview: (message) => renderPreview(message, host),
    rowSummary: directoryRowSummary,
    FunctionIdLabel,
  }
}

/** Words for the calls without a view of their own; the console keeps drawing those. */
export function createDirectoryWordsRenderer(): FunctionCallRenderer {
  return {
    id: 'iii-directory/page.js#words',
    isMatch: (functionId) => WORDS_ONLY_IDS.has(functionId),
    tryRender: () => null,
    rowSummary: directoryRowSummary,
  }
}
