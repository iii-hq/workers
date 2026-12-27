import { Chip, Column, For, type JSX, Page, Row, Scroll, Text } from '@iii-dev/native-ui'

export function Section(props: { title: string; children: JSX.Element }) {
  return (
    <Column gap={8}>
      <Text role="micro" tone="muted">
        {props.title}
      </Text>
      {props.children}
    </Column>
  )
}

/** The last thing a page's pieces said, for a test to read. */
export function Last(props: { tag: string; children: string }) {
  return (
    <Text testTag={`${props.tag}-last`} role="code" tone="secondary" maxLines={1}>
      {props.children}
    </Text>
  )
}

/** A page that scrolls, with the last thing its pieces said on top when `last` is given. */
export function Sheet(props: { title: string; last?: string; tag?: string; children: JSX.Element }) {
  return (
    <Page title={props.title}>
      <Scroll weight={1}>
        <Column gap={20} padding={16}>
          <Text testTag={`${props.tag}-last`} role="code" tone="secondary" visible={props.last !== undefined}>
            {props.last}
          </Text>
          {props.children}
        </Column>
      </Scroll>
    </Page>
  )
}

/** A page whose piece takes what is left under its buttons. */
export function Whole(props: {
  title: string
  tag: string
  last: string
  buttons?: JSX.Element
  children: JSX.Element
}) {
  return (
    <Page
      title={props.title}
      top={
        <Column gap={8} padding={[8, 16]}>
          <Row gap={8} wrap>
            {props.buttons}
          </Row>
          <Last tag={props.tag}>{props.last}</Last>
        </Column>
      }
    >
      {props.children}
    </Page>
  )
}

/** Chips that do something each time they are pressed, `<tag>-<id>`. */
export function Acts(props: { tag: string; acts: readonly (readonly [id: string, text: string, act: () => void])[] }) {
  return (
    <For each={props.acts}>
      {([id, text, act]) => (
        <Chip testTag={`${props.tag}-${id}`} onPress={act}>
          {text}
        </Chip>
      )}
    </For>
  )
}

/** Numbers short enough to read: at most two decimals. */
export const short = (...numbers: number[]) => numbers.map((n) => String(Math.round(n * 100) / 100)).join(', ')
