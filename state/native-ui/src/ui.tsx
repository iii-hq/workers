/** Pieces several pages share. */

import {
  Button,
  Column,
  createMemo,
  EmptyState,
  type JSX,
  Row,
  Show,
  Spinner,
  StatusPanel,
  Text,
} from '@iii-dev/native-ui'

/** `PINNED` with what can be done to it at the end. */
export function Heading(props: { title: string; children?: JSX.Element }) {
  return (
    <Row align="center" justify="spaceBetween">
      <Text role="micro" tone="muted">
        {props.title}
      </Text>
      {props.children}
    </Row>
  )
}

export function Loading(props: { tag?: string }) {
  return (
    <Column weight={1} align="center" justify="center" padding={24}>
      <Spinner testTag={props.tag ?? 'loading'} />
    </Column>
  )
}

export function Failed(props: { what: string; why: string; retry: () => void }) {
  return (
    <Column padding={16}>
      <StatusPanel
        testTag="failed"
        variant="alert"
        headline={props.what}
        detail={props.why}
        action={
          <Button testTag="retry" small onPress={props.retry}>
            Try again
          </Button>
        }
      />
    </Column>
  )
}

export function Nothing(props: { icon: string; title: string; description?: string; children?: JSX.Element }) {
  return (
    <Column weight={1} justify="center">
      <EmptyState testTag="nothing" icon={props.icon} title={props.title} description={props.description}>
        {props.children}
      </EmptyState>
    </Column>
  )
}

/** Draws again for each name, the empty one too: a scope or a key can be called ''. */
export function Named(props: { name: string | null; fallback?: JSX.Element; children: (name: string) => JSX.Element }) {
  const box = createMemo(() => (props.name === null ? null : { name: props.name }), null, {
    equals: (a, b) => a?.name === b?.name,
  })
  return (
    <Show when={box()} keyed fallback={props.fallback}>
      {(it) => props.children(it.name)}
    </Show>
  )
}
