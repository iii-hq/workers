import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { ObserveView } from '@/components/chat/engine/ObserveView'
import { SpawnActivityCard } from '@/components/chat/harness/SpawnView'
import { RegisteredObserverStatusProvider } from '@/components/chat/RegisteredObserverStatus'
import {
  engineFunctionsListEmpty,
  harnessObserveState,
} from '@/stories/fixtures/engine-fixtures'
import type { FunctionCallMessage } from '@/types/chat'
import { FunctionCallCard } from './FunctionCallCard'
import { ObserveLine, observerOfCall } from './ObserveLine'
import { FIRST_PARTY_RENDERERS } from './renderer-registry'

describe('featured first-party renderers', () => {
  it('marks only the spawn card as prominent', () => {
    const spawn = FIRST_PARTY_RENDERERS.find(
      (renderer) => renderer.id === 'first-party/harness-spawn',
    )
    const observe = FIRST_PARTY_RENDERERS.find(
      (renderer) => renderer.id === 'first-party/observe',
    )
    const harnessFamily = FIRST_PARTY_RENDERERS.find(
      (renderer) => renderer.id === 'first-party/harness',
    )
    const engineFamily = FIRST_PARTY_RENDERERS.find(
      (renderer) => renderer.id === 'first-party/engine',
    )

    expect(spawn?.metadata).toEqual({ display: true })
    expect(spawn?.tryRenderDisplay).toBeTypeOf('function')
    expect(spawn?.isMatch('harness::spawn')).toBe(true)
    expect(spawn?.isMatch('submit_result')).toBe(false)
    expect(observe?.metadata?.display).not.toBe(true)
    expect(observe?.tryRenderDisplay).toBeUndefined()
    expect(harnessFamily?.metadata?.display).not.toBe(true)
    expect(engineFamily?.metadata?.display).not.toBe(true)
  })

  it('does not let the observe receipt promote other engine calls', () => {
    const observe = FIRST_PARTY_RENDERERS.find(
      (renderer) => renderer.id === 'first-party/observe',
    )
    const engineFamily = FIRST_PARTY_RENDERERS.find(
      (renderer) => renderer.id === 'first-party/engine',
    )

    expect(observe?.tryRender(engineFunctionsListEmpty)).toBeNull()
    expect(engineFamily?.tryRender(engineFunctionsListEmpty)).not.toBeNull()

    const collapsed = renderToStaticMarkup(
      <FunctionCallCard message={engineFunctionsListEmpty} />,
    )
    const expanded = renderToStaticMarkup(
      <FunctionCallCard message={engineFunctionsListEmpty} defaultOpen />,
    )
    expect(collapsed).not.toContain('no functions returned')
    expect(expanded).toContain('no functions returned')
  })
})

describe('spawn card while the call is in flight', () => {
  const base: FunctionCallMessage = {
    id: 'fc-spawn',
    role: 'function-call',
    functionId: 'harness::spawn',
    functionCallId: 'toolu_spawn',
    description: 'Starting the lead for KAN-47 (one-pager)',
    input: {},
    running: true,
    createdAt: 0,
  }

  it('claims nothing while the arguments are still streaming', () => {
    // Mid-stream the harness hands the console a hollow request: the
    // wrapper's `function` resolved, the payload still being written.
    const streaming: FunctionCallMessage = {
      ...base,
      input: { _streaming: '{"task": "Lead the KAN-47 one-pager: read' },
    }
    const spawn = FIRST_PARTY_RENDERERS.find(
      (renderer) => renderer.id === 'first-party/harness-spawn',
    )
    expect(spawn?.tryRenderRunning?.(streaming)).toBeNull()

    const collapsed = renderToStaticMarkup(
      <FunctionCallCard message={streaming} />,
    )
    expect(collapsed).toContain('Starting the lead for KAN-47 (one-pager)')
    expect(collapsed).not.toContain('data-function-display-slot')
    expect(collapsed).not.toContain('no task')
    expect(collapsed).not.toContain('creating the child session')
    expect(collapsed).not.toContain('spawning')

    const expanded = renderToStaticMarkup(
      <FunctionCallCard message={streaming} defaultOpen />,
    )
    expect(expanded).toContain('streaming…')
    expect(expanded).toContain('Lead the KAN-47 one-pager')
    expect(expanded).not.toContain('no task')
  })

  it('describes the child once the request is whole and the spawn runs', () => {
    const whole: FunctionCallMessage = {
      ...base,
      input: { task: 'Lead the KAN-47 one-pager.', display: { name: 'Lead' } },
    }
    const collapsed = renderToStaticMarkup(<FunctionCallCard message={whole} />)
    expect(collapsed).toContain('data-function-display-slot')
    expect(collapsed).toContain('spawning')
    expect(collapsed).toContain('Lead the KAN-47 one-pager.')
    expect(collapsed).toContain('creating the child session')
    expect(collapsed).not.toContain('no task')
  })
})

describe('spawn activity display', () => {
  const now = Date.UTC(2026, 7, 19, 12, 2)

  it.each([
    ['queued', 'Queued'],
    ['waiting', 'Waiting'],
    ['working', 'Working'],
    ['thinking', 'Thinking'],
    ['messaging', 'Sending a message'],
    ['error', 'Needs attention'],
  ] as const)('renders the %s live state', (status, label) => {
    const html = renderToStaticMarkup(
      <SpawnActivityCard
        title="Review the release"
        task="Audit the release candidate and report blockers."
        status={status}
        activityAt={now - 120_000}
        now={now}
      />,
    )

    expect(html).toContain(`data-subagent-status="${status}"`)
    expect(html).toContain(label)
    expect(html).toContain('Review the release')
    expect(html).toContain(`${label} for 2m`)
  })

  it.each([
    ['ended', 'Ended'],
    ['stopped', 'Stopped'],
  ] as const)('renders the %s terminal state', (status, label) => {
    const html = renderToStaticMarkup(
      <SpawnActivityCard
        title="Reviewer"
        task="Audit the release candidate."
        status={status}
        activityAt={now - 120_000}
        now={now}
      />,
    )

    expect(html).toContain(label)
    expect(html).toContain(`${label} 2m ago`)
  })

  it('never claims the task completed: an ended turn is neutral, not a success', () => {
    const html = renderToStaticMarkup(
      <SpawnActivityCard
        title="Reviewer"
        task="Audit the release candidate."
        status="ended"
        activityAt={now - 5_000}
        now={now}
      />,
    )

    expect(html).toContain('Ended just now')
    expect(html).toContain('data-activity-status-tone="neutral"')
    expect(html).not.toContain('Completed')
    expect(html).not.toContain('Done')
    expect(html).not.toContain('data-iii-icon="circle-check"')
  })

  it('says its state once, with its mark', () => {
    const html = renderToStaticMarkup(
      <SpawnActivityCard
        title="Reviewer"
        task="Audit the release candidate."
        status="working"
        activityAt={now - 120_000}
        now={now}
      />,
    )

    expect(html.match(/role="status"/g)).toHaveLength(1)
    expect(html.match(/Working/g)).toHaveLength(1)
  })

  it('does not present stale activity age as disconnect duration', () => {
    const html = renderToStaticMarkup(
      <SpawnActivityCard
        title="Reviewer"
        task="Audit the release candidate."
        status="disconnected"
        activityAt={now - 10_800_000}
        now={now}
      />,
    )

    expect(html).toContain('Disconnected')
    expect(html).not.toContain('Disconnected for')
  })

  it('is one button into the chat of the sub-agent, with its own face', () => {
    const html = renderToStaticMarkup(
      <SpawnActivityCard
        title="Review the release"
        task="Audit the release candidate."
        status="working"
        sessionId="child-1"
        icon="review"
        color="purple"
        activityAt={now - 120_000}
        now={now}
        onOpen={vi.fn()}
      />,
    )

    expect(html.match(/<button/g)).toHaveLength(1)
    expect(html).toContain(
      'aria-label="Open Review the release sub-agent in a new panel"',
    )
    expect(html).toContain('data-color="purple"')
    expect(html).toContain('data-agent-symbol="review"')
    expect(html).toContain('title="Review the release · child-1"')
  })

  it('shows the assigned task once when it is also the session title', () => {
    const task = 'Audit the release candidate.'
    const html = renderToStaticMarkup(
      <SpawnActivityCard title={task} task={task} status="working" />,
    )

    expect(html.match(/Audit the release candidate\./g)).toHaveLength(1)
  })
})

describe('observe receipt display', () => {
  const receipt = (id: string, once = false) => (
    <ObserveLine observer={{ id, once }} createdAt={Date.now() - 300_000} />
  )
  const registered = (id: string, fired: boolean) =>
    [
      id,
      {
        id,
        functionId: 'state::on-changed',
        delivery: { kind: 'notify' as const },
        fired,
      },
    ] as const

  it('reads from the shared observers whether each still listens', () => {
    const html = renderToStaticMarkup(
      <RegisteredObserverStatusProvider
        loaded
        observersById={
          new Map([
            registered('obs-active', false),
            registered('obs-fired', true),
          ])
        }
      >
        {receipt('obs-active')}
        {receipt('obs-fired', true)}
        {receipt('obs-removed')}
      </RegisteredObserverStatusProvider>,
    )

    expect(html).toContain(
      'data-observer-registration-state="active">Active for 5m · recurring<',
    )
    expect(html).toContain(
      'data-observer-registration-state="ended">Ended · once<',
    )
    expect(html).toContain(
      'data-observer-registration-state="ended">Ended · recurring<',
    )
  })

  it('claims no state until the observers are read', () => {
    const html = renderToStaticMarkup(
      <RegisteredObserverStatusProvider
        loaded={false}
        observersById={new Map()}
      >
        {receipt('obs-loading')}
      </RegisteredObserverStatusProvider>,
    )

    expect(html).toContain('data-observer-registration-state="unknown"')
    expect(html).not.toContain('Active')
  })

  it('omits action from readable observe details while showing filters', () => {
    const html = renderToStaticMarkup(
      <ObserveView
        messageId="observe-1"
        input={{
          function_id: 'session::on-message-added',
          label: 'explorer-messages',
          action: 'new Explorer message received',
          filters: { 'input.session_id': { $eq: 'explorer' } },
        }}
        output={{ observer_id: 'obs-1', once: false }}
      />,
    )

    expect(html).not.toContain('new Explorer message received')
    expect(html).toContain('input.session_id')
    expect(html).toContain('explorer')
  })

  it('does not claim an unsuccessful observe', () => {
    const input = { function_id: 'state::on-changed', label: 'watch' }
    expect(observerOfCall(input, {})).toBeNull()
    expect(observerOfCall(input, { observer_id: 'obs-1', once: true })).toEqual(
      { id: 'obs-1', once: true },
    )
  })

  it('keeps observe details behind the normal function-call disclosure', () => {
    const collapsed = renderToStaticMarkup(
      <FunctionCallCard message={harnessObserveState} />,
    )
    const expanded = renderToStaticMarkup(
      <FunctionCallCard message={harnessObserveState} defaultOpen />,
    )

    expect(collapsed).not.toContain('Observer added')
    expect(collapsed).not.toContain('data-observer-registration-details')
    expect(collapsed).not.toContain('data-function-display-slot=""')
    expect(collapsed).toContain(
      'data-timeline-activity-kind="observer-registration"',
    )
    expect(collapsed).toContain('aria-expanded="false"')

    expect(expanded).not.toContain('Observer added')
    expect(expanded).toContain('data-observer-registration-details')
    expect(expanded).toContain('data-observer-execution-trace')
    expect(expanded).toContain('data-observer-flow-card="when"')
    expect(expanded).toContain('data-observer-flow-card="then"')
    expect(expanded).toContain('Show raw')
    expect(expanded).toContain('chat-tool-row__body')
    expect(expanded).toContain('data-timeline-activity-kind="function"')
    expect(expanded).not.toContain(
      'data-timeline-activity-kind="observer-registration"',
    )
    expect(expanded).toContain('aria-expanded="true"')
  })
})
