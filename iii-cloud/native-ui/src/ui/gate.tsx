/** What stands before the projects: signing in, a key that opens one environment only, nothing made yet, no answer. */

import {
  type Accessor,
  Button,
  Column,
  EmptyState,
  iii,
  type JSX,
  Match,
  Show,
  Spinner,
  Text,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import { isBusy, openUrl, signIn } from '../actions'
import { why } from '../model/words'
import { again, type World } from '../store'

function SignIn(props: { world: World }) {
  const look = () => props.world.look().value
  const code = () => (look()?.sign === 'waiting' ? look()?.code : null)
  return (
    <Show
      when={code()}
      fallback={
        <EmptyState
          testTag="signed-out"
          icon="cloud"
          title={look()?.sign === 'expired' ? 'Your sign-in ended' : 'Sign in to iii cloud'}
          description="See what runs there, what needs you, and put it right from here."
          actions={
            <Button testTag="sign-in" kind="primary" loading={isBusy('sign in')} onPress={() => void signIn()}>
              Sign in
            </Button>
          }
        />
      }
    >
      {(c: Accessor<{ code: string; url: string }>) => (
        <Column testTag="code" gap={16} padding={[48, 24]} align="center">
          <Text role="heading" align="center">
            Type this code in the browser
          </Text>
          <Text role="code" size={34} selectable testTag="user-code">
            {c().code}
          </Text>
          <Text tone="muted" align="center">
            This page goes on by itself when it is done.
          </Text>
          <Button testTag="open-browser" kind="primary" icon="external-link" onPress={() => openUrl(c().url)}>
            Open the browser
          </Button>
        </Column>
      )}
    </Show>
  )
}

export function Gate(props: {
  world: World
  /** What it opens needs nobody's project. */
  bare?: boolean
  children: JSX.Element
}) {
  const look = () => props.world.look()
  const failed = () => (look().value ? null : look().error)
  const unread = () => props.world.projects().length === 0 && props.world.silent().length > 0
  return (
    <Choose fallback={<Spinner testTag="loading" padding={32} />}>
      <Match when={failed()}>
        {(e: Accessor<Error>) => (
          <EmptyState
            testTag="error"
            icon="cloud"
            title="Couldn’t read iii cloud"
            description={why(e())}
            actions={
              <Button testTag="retry" small enabled={iii.env.online} onPress={() => again()}>
                Try again
              </Button>
            }
          />
        )}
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
        <EmptyState
          testTag="error"
          icon="cloud"
          title="Couldn’t read your projects"
          description={why(props.world.silent()[0]?.error)}
          actions={
            <Button testTag="retry" small enabled={iii.env.online} onPress={() => again()}>
              Try again
            </Button>
          }
        />
      </Match>
      <Match when={props.world.ready() && props.world.projects().length === 0}>
        <EmptyState
          testTag="no-project"
          icon="box"
          title="No project yet"
          description="A project you put in iii cloud shows here, with what it needs from you."
        />
      </Match>
      <Match when={props.world.ready()}>{props.children}</Match>
    </Choose>
  )
}
