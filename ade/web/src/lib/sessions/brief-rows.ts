/**
 * Whose long results the console asks for in brief.
 *
 * A closed row needs an exit code or a count, not 200 kB of output.
 * session-manager can leave the output out and send a brief of it; the row
 * fetches the whole when it is opened. A row takes a brief only when whoever
 * words it says that it reads the same: a worker's renderer with
 * `rowFromBrief`, the console with the list below. Every other result comes
 * whole, as before.
 */

import { getExtRenderers } from '@/lib/ui-slots'
import type { FunctionCallRenderer } from '@/types/injectable-ui'
import type { ResultBrief } from './types'

/**
 * The console words these rows even when a worker draws the open card.
 * Exact ids only. Calls that return pictures, including web::fetch, stay
 * whole for the chat and side panel. See `brief-rows.test.ts` for each id.
 */
export const OWN_BRIEF_ROWS: readonly string[] = [
  'coder::read-file',
  'coder::search',
  'coder::tree',
  'coder::list-folder',
  'coder::change-diff',
  'shell::exec',
  'shell::exec_bg',
  'shell::status',
  'shell::list',
  'shell::fs::ls',
  'shell::fs::read',
  'shell::fs::grep',
  'shell::fs::sed',
  'shell::workspace::list',
  'shell::turns::get',
  'shell::turns::list',
  'shell::pty::sessions',
  'database::query',
  'database::transactionQuery',
  'database::runStatement',
  'database::executeBatch',
  'database::transaction',
  'database::browseTable',
  'database::listTables',
  'database::listDatabases',
  'database::describeTable',
  'database::describeSchema',
  'database::schemaDiagram',
  'database::columnStats',
  'database::distinctValues',
  'database::explain',
  'database::history',
  'database::listSavedQueries',
  'fp::pipe',
  'fp::batch',
  'fp::get',
  'fp::getOr',
  'fp::map',
  'fp::filter',
  'fp::take',
  'fp::drop',
  'fp::uniq',
  'fp::uniqBy',
  'fp::differenceBy',
  'fp::compact',
  'fp::flatten',
  'fp::sortBy',
  'fp::reverse',
  'fp::split',
  'fp::join',
  'fp::groupBy',
  'browser::snapshot',
  'browser::elements',
  'browser::run',
  'browser::evaluate',
  'browser::execute',
  'browser::dom::read',
  'browser::styles::read',
  'browser::console::read',
  'browser::network::read',
  'browser::history::list',
  'browser::downloads::list',
  'browser::sessions::list',
  'browser::tabs::list',
  'browser::cookies::list',
  'browser::pdf',
  'browser::download',
  'browser::fetch',
  'browser::auto-fetch',
  'browser::dynamic-fetch',
  'browser::stealthy-fetch',
  'browser::session-fetch',
  'browser::extract',
  'browser::css',
  'browser::xpath',
  'browser::regex',
  'browser::find',
  'browser::find-by-text',
  'browser::find-by-regex',
  'browser::find-similar',
  'browser::describe',
  'browser::to-markdown',
  'browser::crawl',
  'browser::crawl::items',
  'browser::map',
  'github::exec',
  'github::api',
  'github::pr::list',
  'github::pr::view',
  'github::pr::diff',
  'github::pr::checks',
  'github::pr::files',
  'github::pr::attention',
  'github::pr::event-detail',
  'github::pr::artifacts',
  'github::pr::artifact',
  'github::issue::list',
  'github::issue::view',
  'github::repo::list',
  'github::repo::view',
  'github::repo::overview',
  'github::repo::choices',
  'github::repo::recent',
  'github::repo::options',
  'github::pending',
  'github::item',
  'github::run::list',
  'github::run::view',
  'github::run::failed-log',
  'github::workflow::list',
  'github::release::list',
  'github::release::view',
  'github::search::code',
  'github::search::issues',
  'github::search::prs',
  'github::search::repos',
  'memory::get',
  'memory::list',
  'memory::recall',
  'memory::preview',
  'memory::journal',
  'memory::transcript',
  'memory::tags',
  'memory::bank::list',
  'memory::rule::list',
  'memory::rest',
  'mcp-client::servers::list',
  'mcp-client::managed::list',
  'mcp-client::process::logs',
  'sandbox::exec',
  'sandbox::run',
  'sandbox::list',
  'sandbox::fs::ls',
  'sandbox::fs::read',
  'sandbox::fs::grep',
  'sandbox::fs::sed',
  'sandbox-code-runner::run',
  'sandbox-code-runner::list_runtimes',
  'code-runner::run',
  'engine::functions::list',
  'engine::functions::info',
  'engine::workers::list',
  'engine::workers::info',
  'engine::observers::list',
  'engine::observers::get',
  'harness::metrics',
  'harness::status',
  'workflow::status',
  'workflow::node-result',
  'state::get',
  'state::list',
  'state::list_keys',
  'state::list_groups',
  'router::models::list',
  'directory::search_functions',
  'directory::skills::list',
  'directory::skills::get',
  'directory::skills::index',
  'directory::system-prompts::list',
  'directory::system-prompts::get',
  'directory::agents::list',
  'directory::registry::workers::list',
  'directory::registry::workers::info',
  'pdf::to-markdown',
  'pdf::extract-text',
  'pdf::extract-items',
  'pdf::extract-regions',
]

/**
 * The functions to ask briefs for. One that another renderer words or keeps
 * on show in a closed group stays whole until that one agrees too.
 */
export function briefFunctions(
  renderers: readonly FunctionCallRenderer[] = getExtRenderers().map(
    (entry) => entry.renderer,
  ),
): string[] {
  const names = new Set([...OWN_BRIEF_ROWS, ...renderers.flatMap(namedBy)])
  return [...names].filter(
    (name) =>
      !renderers.some(
        (renderer) => needsWhole(renderer, name) && claims(renderer, name),
      ),
  )
}

/** A worker's own code: it may hand over anything. */
function namedBy({ rowFromBrief }: FunctionCallRenderer): string[] {
  if (!Array.isArray(rowFromBrief)) return []
  return rowFromBrief.filter((name) => typeof name === 'string')
}

function needsWhole(renderer: FunctionCallRenderer, name: string): boolean {
  if (renderer.metadata?.display) return true
  return !!renderer.rowSummary && !namedBy(renderer).includes(name)
}

function claims(renderer: FunctionCallRenderer, functionId: string): boolean {
  try {
    return renderer.isMatch(functionId)
  } catch {
    return true
  }
}

/** A brief as the output it stands for, for what reads a closed row's words. */
export function briefOutput(brief: ResultBrief | undefined): unknown {
  return brief && { content: brief.content, details: brief.details }
}
