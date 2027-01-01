/**
 * A night of eight workers, told step by step on the workers page. The functions and their arguments are the real
 * ones (each worker's README); the backup that fails is made up.
 */

import type { Hue } from './hues'

export interface Step {
  worker: string
  hue: Hue
  /** What happens, as somebody would say it. */
  says: string
  /** The function it happens in. */
  fn: string
  /** What joins it to the one before: a line of yours, or nothing, because the worker already listens. */
  code: string | null
  /** Said when there is nothing to write. */
  itself?: string
}

export const RELAY: Step[] = [
  {
    worker: 'Cron',
    hue: 'yellow',
    says: 'It’s two in the morning. The backup is due.',
    fn: 'cron::on-tick',
    code: `iii.observe(
  { function_id: 'cron::on-tick', args: { expression: '0 0 2 * * *' } },
  'backups::ask',
)`,
  },
  {
    worker: 'Queue',
    hue: 'orange',
    says: 'It joins the line, and gets three tries.',
    fn: 'queue::on-message',
    code: `iii.observe(
  { function_id: 'queue::on-message', args: { topic: 'backups', max_retries: 3 } },
  'backups::run',
)`,
  },
  {
    worker: 'Sentinel',
    hue: 'fuchsia',
    says: 'The disk is full, three times. That’s a new problem.',
    fn: 'sentinel::on-log',
    code: null,
    itself: 'Nothing to write. Sentinel observes every worker’s errors from the moment it is installed.',
  },
  {
    worker: 'Kanban',
    hue: 'indigo',
    says: 'So there is a ticket for it.',
    fn: 'kanban::ticket::create',
    code: `iii.observe(
  { function_id: 'sentinel::on-group-changed', filters: { 'input.op': { $eq: 'created' } } },
  'ops::open-ticket',
)`,
  },
  {
    worker: 'Harness',
    hue: 'pink',
    says: 'An agent takes the ticket.',
    fn: 'harness::send',
    code: `iii.observe(
  { function_id: 'kanban::on-change', args: { events: ['ticket.created'] } },
  'ops::call-an-agent',
)`,
  },
  {
    worker: 'GitHub',
    hue: 'blue',
    says: 'It keeps fewer old copies, and opens a pull request.',
    fn: 'github::pr::create',
    code: null,
    itself: 'Nothing to write. A worker’s functions are the agent’s tools, as far as you allow them.',
  },
  {
    worker: 'Memory',
    hue: 'cyan',
    says: 'Noted: thirty copies fit on that disk, not ninety.',
    fn: 'memory::on-turn-completed',
    code: null,
    itself: 'Nothing to write. Memory reads each turn when it ends, and keeps what will matter later.',
  },
  {
    worker: 'State',
    hue: 'lime',
    says: 'The next night it works. Every screen that shows it knows.',
    fn: 'state::on-changed',
    code: `iii.observe(
  { function_id: 'state::on-changed', filters: { 'input.scope': { $eq: 'backups' } } },
  'status::redraw',
)`,
  },
]
