/** The way up: the pull request from one environment's branch to production's. Merging it, on GitHub, is what sends it. */

import { Button, Column, Row, Show, Text } from '@iii-dev/native-ui'
import { isBusy, openUrl, pullRequest, takenUp, takeUp, upKey } from '../actions'
import type { Commit } from '../model/api'
import type { Ready } from '../model/versions'
import { FN, type World } from '../store'
import { Small } from './parts'

export function WayUp(props: {
  ready: Ready
  /** The newest commits of the branch it comes from; null: not read. */
  commits: readonly Commit[] | null
  world: World
  testTag: string
  /** Under a card's title, where `production` is said already. */
  small?: boolean
  brief?: boolean
  /** Whether what it does is said in a line under it. */
  told?: boolean
  weight?: number
  /** Another word for it, where the page is about what comes. */
  label?: string
}) {
  const page = () => pullRequest(props.ready)
  const able = () => props.world.can(FN.promote)
  const done = () => takenUp(props.ready)
  const failed = () => {
    const d = done()
    return d && 'failed' in d ? d.failed : null
  }
  const opened = () => {
    const d = done()
    return d && 'number' in d ? d : null
  }
  const label = () => props.label ?? (props.brief ? 'Pull request' : `Open the pull request to ${props.ready.to.name}`)
  const link = (text: string, url: string) => (
    <Button
      testTag={props.testTag}
      kind={props.brief ? 'ghost' : 'primary'}
      small={props.small}
      weight={props.weight}
      trailingIcon="arrow-up-right"
      onPress={() => openUrl(url)}
    >
      {text}
    </Button>
  )
  return (
    <Show when={page()}>
      {(url) => (
        <Column gap={6} weight={props.brief ? undefined : 1}>
          <Row>
            <Show
              when={opened()}
              fallback={
                <Show when={able() && !failed()} fallback={link(failed() ? 'Open it on GitHub' : label(), url())}>
                  <Button
                    testTag={props.testTag}
                    kind={props.brief ? 'ghost' : 'primary'}
                    small={props.small}
                    weight={props.weight}
                    loading={isBusy(upKey(props.ready))}
                    onPress={() => void takeUp(props.ready, props.commits)}
                  >
                    {label()}
                  </Button>
                </Show>
              }
            >
              {(pr) => link(`Pull request #${pr().number}`, pr().url)}
            </Show>
          </Row>
          <Show when={failed()}>
            {(why) => (
              <Text role="small" tone="danger" maxLines={4} testTag={`${props.testTag}:failed`}>
                {why()}
              </Text>
            )}
          </Show>
          <Show when={props.told}>
            <Small>
              {opened()
                ? 'Nothing goes live until it is merged, on GitHub.'
                : able() && !failed()
                  ? `It takes what ${props.ready.from.name} runs, and nothing newer. Nothing goes live until it is merged.`
                  : 'GitHub opens it with every commit of the branch. Nothing goes live until it is merged.'}
            </Small>
          </Show>
        </Column>
      )}
    </Show>
  )
}
