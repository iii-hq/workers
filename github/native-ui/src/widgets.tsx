/**
 * What GitHub puts on Home. They read what the pages read (one VM, one
 * store): a Home with all of them asks the worker once.
 */

import { type Accessor, Column, defineWidget, type JSX, Meter, Show, Spinner, Text, Widget } from '@iii-dev/native-ui'
import type { Pending } from './model/api'
import { count, failureText } from './model/say'
import { type Reading, usePending } from './store'

/** The widget's view once there is something to draw; before that, why not. */
function Ready<T>(props: { of: Reading<T>; children: (v: Accessor<T>) => JSX.Element }) {
  const why = () => {
    const e = props.of.error()
    return e ? failureText(e.code, e.message).title : ''
  }
  return (
    <Show
      when={props.of.value()}
      fallback={
        <Column weight={1} justify="center" align="center">
          <Show when={why()} fallback={<Spinner />}>
            <Text testTag="widget-error" role="small" tone="muted" align="center" maxLines={3}>
              {why()}
            </Text>
          </Show>
        </Column>
      }
    >
      {(v: Accessor<NonNullable<T>>) => props.children(v as Accessor<T>)}
    </Show>
  )
}

// ── For you ─────────────────────────────────────────────────────────────────

export const waiting = defineWidget({
  title: 'For you',
  icon: 'git-pull-request',
  blurb: 'How many issues and pull requests wait for you, by repository',
  sizes: ['S'],
  size: 'S',
  view: WaitingView,
})

function WaitingView() {
  const pending = usePending()
  const busy = (p: Pending) => p.repos.filter((r) => r.items.length)
  const n = (p: Pending) => busy(p).reduce((sum, r) => sum + r.items.length, 0)
  return (
    <Widget testTag="waiting" title="For you" open="root">
      <Ready of={pending}>
        {(p) => (
          <Column weight={1} justify="spaceBetween">
            <Text testTag="waiting-count" role="display">
              {n(p()) || 'Nothing'}
            </Text>
            <Column gap={8}>
              <Meter
                visible={n(p()) > 0}
                values={busy(p()).slice(0, 6).map((r) => r.items.length)}
                labels={busy(p()).slice(0, 6).map((r) => r.repo)}
                thickness={8}
              />
              <Text role="small" tone="muted" maxLines={1}>
                {n(p()) ? `in ${count(busy(p()).length, 'repository', 'repositories')}` : 'waits for you'}
              </Text>
            </Column>
          </Column>
        )}
      </Ready>
    </Widget>
  )
}
