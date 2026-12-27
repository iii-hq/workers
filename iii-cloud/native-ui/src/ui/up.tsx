/** The way up to the next environment: a page of its own (pages/up.tsx), and the button that leads there from every other. */

import { Button, Column, iii, Show } from '@iii-dev/native-ui'
import { openUrl, takenUp } from '../actions'
import type { Ready } from '../model/versions'
import { Small } from './parts'

export const openUp = (r: Ready): void =>
  void iii.nav.push('up', { project: r.project.id, from: r.from.id, to: r.to.id })

export function WayUp(props: {
  ready: Ready
  testTag: string
  small?: boolean
  weight?: number
  /** Another word for it, where the page is about what comes. */
  label?: string
}) {
  /** Opened here already: from then on it goes on at GitHub. */
  const opened = () => {
    const d = takenUp(props.ready)
    return d && 'number' in d ? d : null
  }
  return (
    <Column gap={6} weight={props.weight}>
      <Show
        when={opened()}
        fallback={
          <Button testTag={props.testTag} kind="primary" small={props.small} onPress={() => openUp(props.ready)}>
            {props.label ?? `Bring them to ${props.ready.to.name}`}
          </Button>
        }
      >
        {(pr) => (
          <>
            <Button
              testTag={props.testTag}
              kind="primary"
              small={props.small}
              trailingIcon="arrow-up-right"
              onPress={() => openUrl(pr().url)}
            >
              {`Pull request #${pr().number}`}
            </Button>
            <Small>Nothing goes live until it is merged, on GitHub.</Small>
          </>
        )}
      </Show>
    </Column>
  )
}
