/** What stands before the projects: signing in, a key that opens one environment only, nothing made yet, no answer. */

import { Button, createMemo, EmptyState, type JSX, Match, Page, Show, Spinner } from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import { isBusy, signIn } from '../actions'
import { and } from '../model/words'
import { unseenIn, type World } from '../store'
import { mayBegin, openNew } from './begin'
import { Silence } from './parts'
import { SignIn } from './signin'
import { Refused } from './until'

export function Gate(props: {
  world: World
  /** The page is of use without any project. */
  empty?: boolean
  /** Nor does it wait for them: it asks iii cloud for something else. */
  bare?: boolean
  children: JSX.Element
}) {
  const look = () => props.world.look()
  const failed = () => (look().value ? null : look().error)
  const unread = () => props.world.projects().length === 0 && props.world.silent().length > 0
  return (
    <Choose fallback={<Spinner testTag="loading" padding={32} />}>
      <Match when={failed()}>
        <Refused error={failed()} testTag="error" icon="cloud" title="Couldn’t read iii cloud" />
      </Match>
      <Match when={look().value && look().value?.sign !== 'in'}>
        <SignIn world={props.world} />
      </Match>
      <Match when={look().value?.key}>
        <EmptyState
          testTag="one-key"
          icon="key-round"
          title="Signed in with one environment’s key"
          description="It opens that environment only. Sign in with the browser to see every project here."
          actions={
            <Button testTag="sign-in" kind="primary" loading={isBusy('sign in')} onPress={() => void signIn()}>
              Sign in
            </Button>
          }
        />
      </Match>
      <Match when={props.bare && look().value}>{props.children}</Match>
      <Match when={props.world.ready() && unread()}>
        <Refused
          error={props.world.silent()[0]?.error}
          testTag="error"
          icon="cloud"
          title="Couldn’t read your projects"
        />
      </Match>
      <Match when={!props.empty && props.world.ready() && props.world.projects().length === 0}>
        <EmptyState
          testTag="no-project"
          icon="box"
          title="No project yet"
          description={
            mayBegin(props.world)
              ? 'Put a repository online, and it shows here with what it needs from you.'
              : 'A project of your team shows here, with what it needs from you.'
          }
          actions={
            <Show when={mayBegin(props.world)}>
              <Button testTag="new-project" kind="primary" icon="plus" onPress={openNew}>
                New project
              </Button>
            </Show>
          }
        />
      </Match>
      <Match when={props.world.ready()}>{props.children}</Match>
    </Choose>
  )
}

/** What was looked for and isn't there: it was deleted, or it is of a team that can't be read now. */
export function Gone(props: { world: World; what: 'environment' | 'project' }) {
  const unseen = createMemo(() => unseenIn(props.world))
  return (
    <EmptyState
      testTag="gone"
      icon="box"
      title={unseen().length ? 'It can’t be read' : 'It isn’t here any more'}
      description={
        unseen().length
          ? `iii cloud doesn’t answer for ${and(unseen(), 3)}, where it may be.`
          : `This ${props.what} was deleted, or you can’t open it.`
      }
    />
  )
}

/** A page about every project: what can't be read over it, and what stands before them in its place. */
export const AllPage = (props: { world: World; testTag: string; title: string; children: JSX.Element }) => (
  <Page testTag={props.testTag} title={props.title} top={<Silence world={props.world} />}>
    <Gate world={props.world}>{props.children}</Gate>
  </Page>
)
