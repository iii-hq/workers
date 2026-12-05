/**
 * Text draws one string in a `role` (its type style) and a `tone` (its color).
 * `maxLines` cuts it with an ellipsis where `overflow` says; `onPress` makes it a link.
 */
import { Card, Column, createSignal, defineApp, Page, Scroll, Text } from '@iii-dev/native-ui'

const LONG =
  'packages/native-ui-docs/examples/a-file-with-a-rather-long-name-that-will-not-fit-on-one-line-of-a-phone.tsx'

function Root() {
  const [taps, setTaps] = createSignal(0)
  return (
    <Page title="Text">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="title">A title</Text>
          <Text>
            Body text is the default role: 14 px, the app's sans serif. It wraps onto as many lines as it needs, unless
            maxLines says otherwise.
          </Text>
          <Text tone="secondary">tone="secondary" for supporting text.</Text>
          <Text tone="muted">tone="muted" for hints and metadata.</Text>
          <Text role="micro" tone="muted">
            maxLines={1}, overflow end, middle and clip
          </Text>
          <Card gap={6}>
            <Text role="code" maxLines={1} overflow="end">
              {LONG}
            </Text>
            <Text role="code" maxLines={1} overflow="middle">
              {LONG}
            </Text>
            <Text role="code" maxLines={1} overflow="clip">
              {LONG}
            </Text>
          </Card>
          <Text role="micro" tone="muted">
            align
          </Text>
          <Text align="start">Start</Text>
          <Text align="center">Center</Text>
          <Text align="end">End</Text>
          <Text role="micro" tone="muted">
            onPress and selectable
          </Text>
          <Text tone="accent" onPress={() => setTaps(taps() + 1)}>
            {`Tap me (${taps()} taps)`}
          </Text>
          <Text selectable role="id">
            run_01JD8X4Q2W, selectable: press and hold to copy
          </Text>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
