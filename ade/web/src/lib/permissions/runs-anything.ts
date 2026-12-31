import { globCovers } from '@/lib/backend/approval-gate-patterns'

/** Agents of other harnesses: they do whatever their prompt says. */
const AGENTS = [
  'codex',
  'grok',
  'devin',
  'opencode',
  'pi',
  'cursor',
  'hermes',
  // The `claude-code` worker.
  'claude',
]

/**
 * Functions that do whatever their arguments say, and those that write what
 * other functions act on. No lasting answer covers one, even if its worker
 * says that it needs nobody. A second lock, so it need not be complete: a
 * function whose worker says nothing gets no such answer either. The test beside
 * it finds a new one by its arguments, where its worker keeps schemas.
 */
export const RUNS_ANYTHING: readonly string[] = [
  // Code and commands.
  'shell::exec',
  'shell::exec_bg',
  'shell::pty::*',
  'code-runner::*',
  'sandbox-code-runner::*',
  'sandbox-libkrun::*',
  'sandbox::*',
  'tmux::*',
  'browser::evaluate',
  'browser::execute',
  'browser::render-html',
  'github::exec',
  'github::workflow::run',
  // Any file, also one that is run later.
  'shell::fs::write',
  'shell::fs::sed',
  'shell::fs::mv',
  'shell::fs::rm',
  'shell::fs::chmod',
  'coder::create-file',
  'coder::update-file',
  'coder::move',
  'coder::delete-file',
  // SQL, also where it only reads: what it reads is in the statement.
  'database::query',
  'database::explain',
  'database::execute',
  'database::executeBatch',
  'database::prepareStatement',
  'database::runStatement',
  'database::transaction',
  'database::transactionQuery',
  'database::transactionExecute',
  // Any route or method of somebody's API.
  'github::api',
  'slack::call',
  'devin::api',
  'iii-cloud::api',
  'iii-cloud::api::write',
  // A goal or a step on a screen.
  'browser::act',
  'browser::run',
  'computer::act',
  'computer::run',
  // Tools of somebody else's server, described by that server.
  'mcp::*',
  // Other functions, by name, now or later.
  'fp::pipe',
  'fp::batch',
  'harness::observe',
  'harness::function::call',
  'workflow::start',
  'cron::schedules::create',
  'cron::schedules::update',
  'cron::schedules::resume',
  'cron::schedules::run',
  'engine::queue::enqueue',
  'iii::durable::publish',
  'queue::enqueue',
  'queue::publish',
  'queue::replace',
  'a2ui::binding::set',
  'mcp-client::managed::put',
  'mcp-client::managed::invoke',
  // What an agent is told, now or from its next chat on.
  'directory::agents::create',
  'directory::agents::update',
  'directory::system-prompts::create',
  'directory::system-prompts::update',
  'directory::skills::create',
  'directory::skills::update',
  'harness::chat-settings::set',
  'session::append',
  'session::append-many',
  'session::store::*',
  'harness::spawn',
  'harness::send',
  'hermes::send',
  'pi::steer',
  'pi::follow_up',
  'pi::task',
  'claude::task',
  'claude-code::harness::*',
  'devin::session::create',
  'devin::session::message',
  'iii-cloud::agent::send',
  ...AGENTS.flatMap((agent) => [`${agent}::run`, `${agent}::start`]),
  // Stored state and settings, which other workers act on.
  'state::set',
  'state::update',
  'state::delete',
  'state::compare-and-set',
  'state::barrier',
  'state::claim-namespace',
  'configuration::*',
  'approval::*',
  'harness::limits::always',
]

export function runsAnything(functionId: string): boolean {
  return RUNS_ANYTHING.some((pattern) => globCovers(pattern, functionId))
}
