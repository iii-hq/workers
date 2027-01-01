import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import type { SystemMessage, UserMessage } from '@/types/chat'
import { registrationFromCall } from './model'
import { ObserverActivityCard } from './ObserverActivityCard'

function record(
  id: string,
  observer: NonNullable<SystemMessage['observer']>,
): SystemMessage {
  return {
    id,
    role: 'system',
    kind: 'observer-fired',
    content: 'observer activity',
    observer,
    createdAt: observer.fired_at,
  }
}

function notification(id: string, payload = '{"build":42}'): UserMessage {
  return {
    id,
    role: 'user',
    content: `[notification] deploy-ready: ${payload}`,
    notification: true,
    observerId: 'obs_1',
    createdAt: 1,
  }
}

describe('ObserverActivityCard', () => {
  it('renders a delivered once observer as one consumed fire', () => {
    const html = renderToStaticMarkup(
      createElement(ObserverActivityCard, {
        record: record('e_obsfired_obs_1_1', {
          observer_id: 'obs_1',
          function_id: 'state::on-changed',
          filters: {
            'input.scope': { $eq: 'deploys' },
            'input.key': { $eq: 'ready' },
          },
          label: 'deploy-ready',
          target: 'harness::send',
          once: true,
          fires: 1,
          retired: true,
          fired_at: 1,
          outcome: 'delivered',
          retirement_reason: 'once_consumed',
        }),
        notification: notification('e_fire_obs_1_1'),
        defaultOpen: true,
      }),
    )
    expect(html).toContain('data-observer-activity-kind="fired"')
    expect(html).toContain('deploy-ready')
    expect(html).toContain('Told this chat · ')
    expect(html).toContain('ONCE · consumed')
    expect(html).toContain('removed automatically')
    expect(html).toContain('&quot;build&quot;')
    expect(html).toContain('>42</span>')
    expect(html).toContain('aria-expanded="true"')
    expect(html).toContain('data-observer-execution-trace="true"')
    expect(html.match(/data-observer-flow-card="/g)).toHaveLength(2)
    expect(html).toContain('data-observer-flow-card="when"')
    expect(html).toContain('data-observer-flow-card="then"')
    expect(html).toContain('Show raw')
    expect(html).not.toContain('Notification called')
  })

  it('keeps manual removal distinct from automatic consumption', () => {
    const html = renderToStaticMarkup(
      createElement(ObserverActivityCard, {
        record: record('e_obsexpired_obs_1', {
          observer_id: 'obs_1',
          function_id: 'cron::on-tick',
          args: { expression: '0 0 9 * * * *' },
          target: 'harness::send',
          once: true,
          retired: true,
          fired_at: 1,
          outcome: 'unregistered',
          retirement_reason: 'unregistered',
        }),
        defaultOpen: true,
      }),
    )
    expect(html).toContain('Observer manually removed')
    expect(html).not.toContain('Open details')
    expect(html).not.toContain('removed automatically')
    expect(html).not.toContain('ONCE · consumed')
  })

  it('says on its row that the call it made failed', () => {
    const html = renderToStaticMarkup(
      createElement(ObserverActivityCard, {
        record: record('e_obsfired_obs_1_1', {
          observer_id: 'obs_1',
          function_id: 'state::on-changed',
          filters: {
            'input.scope': { $eq: 'deploys' },
            'input.key': { $eq: 'ready' },
          },
          label: 'deploy-ready',
          target: 'deploy::release',
          once: false,
          fires: 1,
          retired: false,
          fired_at: 1,
          outcome: 'delivery_failed',
          payload: { event_type: 'state.created', build: 42 },
        }),
        defaultOpen: true,
      }),
    )

    expect(html).toContain('This observer fired, but its delivery failed.')
    expect(html).toContain('Attempted call payload')
    expect(html).toContain('Delivery failed · ')
    expect(html).toContain('data-status="error"')
    expect(html).toContain('state.created')
    expect(html).toContain('deploy::release')
  })

  it('shows a condition that answered "not yet" as waiting, not as a failure', () => {
    const skip = (gate: string, note: string) =>
      renderToStaticMarkup(
        createElement(ObserverActivityCard, {
          record: record(
            `e_obsskip_obs_1_${gate}_0123456789abcdef0123456789abcdef`,
            {
              observer_id: 'obs_1',
              function_id: 'state::on-changed',
              filters: { 'input.scope': { $eq: 'run-r1-w1' } },
              label: 'run r1 w1',
              target: 'harness::send',
              once: true,
              fires: 0,
              retired: false,
              fired_at: 1,
              outcome: 'skipped',
              note,
            },
          ),
          defaultOpen: true,
        }),
      )

    const waiting = skip(
      'condition',
      '`state::barrier` skipped this fire: 1/3 arrived',
    )
    expect(waiting).toContain('data-status="done"')
    expect(waiting).toContain('Waiting · a condition still holds it')
    expect(waiting).toContain('1/3 arrived')
    expect(waiting).not.toContain('Delivery skipped')
    expect(waiting).not.toContain('delivery was skipped')

    const failed = skip('condition-error', '`state::barrier`: call failed')
    expect(failed).toContain('data-status="error"')
    expect(failed).toContain('Delivery skipped')
    expect(failed).not.toContain('a condition still holds it')
  })

  it('shows the action the observer was created with in place of its label', () => {
    const html = renderToStaticMarkup(
      createElement(ObserverActivityCard, {
        record: record('e_obsfired_obs_1_1', {
          observer_id: 'obs_1',
          function_id: 'state::on-changed',
          label: 'dw KAN-38 r1 w2',
          action: 'Results from KAN-41 and KAN-42',
          target: 'harness::send',
          once: true,
          fires: 1,
          retired: true,
          fired_at: 1,
          outcome: 'delivered',
        }),
      }),
    )
    expect(html).toContain('Results from KAN-41 and KAN-42')
    expect(html).not.toContain('dw KAN-38 r1 w2')
  })

  it('names a workflow run observer created with no action, never by its label', () => {
    const html = renderToStaticMarkup(
      createElement(ObserverActivityCard, {
        record: record('e_obsfired_obs_2_1', {
          observer_id: 'obs_2',
          function_id: 'workflow::on-run-completed',
          args: { run_id: 'r_2746898a9abb' },
          label: 'workflow r_2746898a9abb',
          target: 'harness::send',
          once: true,
          fires: 1,
          retired: true,
          fired_at: 1,
          outcome: 'delivered',
        }),
      }),
    )
    expect(html).toContain('Workflow finished')
    expect(html).not.toContain('workflow r_2746898a9abb')
  })

  it('shows a generic source for any worker-defined function', () => {
    const registration = registrationFromCall({
      id: 'call-1',
      observerId: 'obs_1',
      input: {
        function_id: 'database::on-row-changed',
        args: { db: 'primary', table: 'orders' },
        target: { function_id: 'orders::reindex' },
      },
    })
    const html = renderToStaticMarkup(
      createElement(ObserverActivityCard, {
        record: record('e_obsfired_obs_1_1', {
          observer_id: 'obs_1',
          target: 'orders::reindex',
          once: false,
          fires: 1,
          retired: false,
          fired_at: 1,
        }),
        registration,
        defaultOpen: true,
      }),
    )
    expect(html).toContain('database::on-row-changed')
    expect(html).toContain('db')
    expect(html).toContain('primary')
    expect(html).toContain('orders::reindex')
    expect(html).toContain('Observer remains active')
  })

  it('draws the same row for an unpaired notification', () => {
    const html = renderToStaticMarkup(
      createElement(ObserverActivityCard, {
        notification: notification('e_fire_obs_1_0'),
        defaultOpen: true,
      }),
    )
    expect(html).toContain('data-observer-activity-kind="fired"')
    expect(html).toContain('deploy-ready')
    expect(html).not.toContain('Notification called')
  })

  it('optimistically consumes an unpaired delivered once observer', () => {
    const registration = registrationFromCall({
      id: 'call-1',
      observerId: 'obs_1',
      effectiveOnce: true,
      input: {
        function_id: 'state::on-changed',
        filters: { 'input.key': { $eq: 'ready' } },
      },
    })
    const html = renderToStaticMarkup(
      createElement(ObserverActivityCard, {
        notification: notification('e_fire_obs_1_0'),
        registration,
        defaultOpen: true,
      }),
    )
    expect(html).toContain('ONCE · consumed')
    expect(html).toContain('removed automatically')
    expect(html).toContain('fires')
    expect(html).not.toContain('Observer remains active')
  })

  it('is one row until it is opened, and mounts nothing under it', () => {
    const html = renderToStaticMarkup(
      createElement(ObserverActivityCard, {
        record: record('e_obsfired_obs_1_1', {
          observer_id: 'obs_1',
          function_id: 'session::on-message-added',
          filters: { 'input.session_id': { $eq: 'explorer' } },
          label: 'explorer-messages',
          action: 'new Explorer message received',
          target: 'harness::send',
          once: false,
          fires: 1,
          retired: false,
          fired_at: 1,
          outcome: 'delivered',
        }),
      }),
    )
    expect(html).toContain('new Explorer message received')
    expect(html).not.toContain('explorer-messages')
    expect(html).toContain('data-timeline-activity-kind="observer-fired"')
    expect(html).toContain('data-call-glyph="event"')
    expect(html).toContain('data-status="done"')
    expect(html).toContain('data-iii-icon="chevron-right"')
    expect(html).toContain('data-expanded="false"')
    expect(html).toContain('aria-expanded="false"')
    expect(html).not.toContain('data-observer-execution-trace')
  })

  it('preserves actionable non-fire notification prose', () => {
    const message: UserMessage = {
      id: 'e_condfail_obs_1',
      role: 'user',
      content:
        '[notification] observer obs_1 fired but was NOT delivered: condition failed; remove it and observe again.',
      notification: true,
      observerId: 'obs_1',
      createdAt: 1,
    }
    const html = renderToStaticMarkup(
      createElement(ObserverActivityCard, { notification: message }),
    )
    expect(html).toContain('fired but was NOT delivered')
    expect(html).toContain('remove it and observe again')
    expect(html).not.toContain('data-observer-activity-kind')
  })

  it('heads a harness notice in iii words over its full prose', () => {
    const message: UserMessage = {
      id: 'e_condfail_sub_1',
      role: 'user',
      content:
        '[notification] binding sub_1 `ready` observing `state::on-changed` args {"scope":"ops"} fired but was NOT delivered: condition timed out. The observer stays active.',
      notification: true,
      observerId: 'sub_1',
      createdAt: 1,
    }
    const html = renderToStaticMarkup(
      createElement(ObserverActivityCard, { notification: message }),
    )
    expect(html).toContain(
      'Observing state::on-changed · fired but not delivered',
    )
    // The prose stays: it tells the agent (and the reader) what to do next.
    expect(html).toContain('condition timed out')
  })
})
