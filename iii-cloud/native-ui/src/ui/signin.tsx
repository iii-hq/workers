/**
 * Signing in: a code, in letters big enough to read from another screen, and
 * one button that copies it and opens the page it is typed in. That page is
 * the only one of iii cloud's that this app ever opens (D11).
 */

import {
  type Accessor,
  Button,
  Column,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  IconButton,
  iii,
  Row,
  Scroll,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { copy, isBusy, openUrl, signIn } from '../actions'
import { codeSize, LETTER_GAP, rowsOf } from '../model/begin'
import type { World } from '../store'
import { room, Small } from './parts'

type Code = { code: string; url: string; until: number | null }

const addressOf = (url: string): string => url.replace(/^https?:\/\//, '').replace(/[?#].*$/, '')

function Typed(props: { of: Accessor<Code> }) {
  const c = () => props.of()
  const [opened, setOpened] = createSignal<string | null>(null)
  const there = () => opened() === c().code
  const phone = () => room() === 'phone'
  const letters = createMemo(() => rowsOf(c().code, 99).flat())
  /** The code is the page: it takes all the width there is for it. */
  const big = createMemo(() => codeSize(letters().length, Math.min(iii.env.width - (phone() ? 48 : 80), 940)))
  const go = async () => {
    await copy(c().code, 'The code is copied')
    setOpened(c().code)
    openUrl(c().url)
  }
  const start = () => (phone() ? 'start' : 'center')
  const Go = () => (
    <Column gap={8} align={phone() ? undefined : 'center'}>
      <Row>
        <Button
          testTag="open-browser"
          kind={there() ? 'outline' : 'primary'}
          icon={there() ? undefined : 'copy'}
          weight={phone() ? 1 : undefined}
          onPress={() => void go()}
        >
          {there() ? 'Open the page again' : 'Copy it and open the page'}
        </Button>
      </Row>
      <Small>{there() ? 'Or type it on any computer, at the same address.' : 'No password comes to this app.'}</Small>
    </Column>
  )
  return (
    <Column weight={1} testTag="code">
      <Scroll weight={1}>
        <Column
          gap={phone() ? 28 : 36}
          padding={phone() ? [24, 24] : [Math.max(40, Math.round((iii.env.height - 520) / 2)), 40, 40, 40]}
          align={start()}
        >
          <Column gap={8} align={start()}>
            <Text role="display">{there() ? 'Waiting for you there' : 'Type this at iii cloud'}</Text>
            <Text role="large" tone="secondary">
              {there()
                ? 'This page goes on by itself as soon as you let your iii in.'
                : 'So your iii can show your projects and work on them for you.'}
            </Text>
          </Column>
          <Column gap={16} testTag="user-code" a11yLabel={`Your code is ${letters().join(' ')}`}>
            <For each={rowsOf(c().code, big().across)}>
              {(row) => (
                <Row gap={LETTER_GAP}>
                  <For each={row}>
                    {(letter) => (
                      <Column width={big().cell} gap={4}>
                        <Text role="code" size={big().size} align="center" maxLines={1} overflow="clip">
                          {letter}
                        </Text>
                        <Divider />
                      </Column>
                    )}
                  </For>
                </Row>
              )}
            </For>
          </Column>
          <Row gap={12} align="center">
            <Text role="codeSmall" selectable testTag="address">
              {addressOf(c().url)}
            </Text>
            <Show when={c().until}>
              {(at) => (
                <Row gap={4} align="center">
                  <Small>good until</Small>
                  <Timestamp at={at()} style="time" role="small" tone="muted" testTag="until" />
                </Row>
              )}
            </Show>
            <IconButton
              testTag="another-code"
              icon="refresh-cw"
              label="Another code"
              enabled={iii.env.online && !isBusy('sign in')}
              onPress={() => void signIn()}
            />
          </Row>
          <Show when={!phone()}>
            <Go />
          </Show>
        </Column>
      </Scroll>
      <Show when={phone()}>
        <Divider />
        <Column padding={[12, 16]}>
          <Go />
        </Column>
      </Show>
    </Column>
  )
}

export function SignIn(props: { world: World }) {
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
            <Button
              testTag="sign-in"
              kind="primary"
              loading={isBusy('sign in')}
              enabled={iii.env.online}
              onPress={() => void signIn()}
            >
              Sign in
            </Button>
          }
        />
      }
    >
      {(c: Accessor<Code>) => <Typed of={c} />}
    </Show>
  )
}
