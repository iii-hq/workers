import { Column, type JSX, Page, Scroll, Text, usePage } from '@iii-dev/native-ui'

/**
 * The moment the page is about: the `now` its params carry, so a host that
 * fixes its clock (a screenshot test) can say which, else the script's.
 */
export function useNow(): number {
  const { now } = usePage().params
  return typeof now === 'number' ? now : Date.now()
}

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
