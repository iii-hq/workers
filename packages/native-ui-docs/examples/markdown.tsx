/**
 * Markdown draws CommonMark with GFM tables, strikethrough and autolinks. The
 * host opens no link: a tap is `onLink(href)`, and the app decides what to do.
 */
import { Card, Column, createSignal, defineApp, iii, Markdown, Page, Scroll, Text } from '@iii-dev/native-ui'

const DOC = `## Release notes

The **catalogue 3** adds data views: \`Chart\`, \`Stat\`, \`Gauge\`, \`Meter\`, \`Steps\` and ~~more~~ \`Waveform\`.

- Tables, lists and code blocks
- Links come back to the app:
  - [the docs](https://iii.dev/components)
  - [a ticket](docs:DOC-12)

| Piece | Since | Kind |
| --- | --- | --- |
| Markdown | 2 | content |
| Chart | 3 | data |

\`\`\`ts
const answer = await iii.call('docs::echo', { text: 'hi' })
\`\`\`

> Raw <b>HTML</b> shows as text, and images as their alt text.`

function Root() {
  const [last, setLast] = createSignal('Tap a link')
  const open = (href: string) => {
    setLast(href)
    // The app decides: web links ask the host to open them, app links navigate.
    if (href.startsWith('https:')) void iii.openUrl(href)
  }
  return (
    <Page title="Markdown">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Markdown testTag="md" selectable onLink={open}>
            {DOC}
          </Markdown>
          <Text role="small" tone="muted">
            {`onLink: ${last()}`}
          </Text>
          <Text role="micro" tone="muted">
            dense: the small type of a comment
          </Text>
          <Card>
            <Markdown dense onLink={open}>
              {'Looks good. One nit: `maxLines` should be **2** here, see [the design](https://iii.dev/components).'}
            </Markdown>
          </Card>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 2, pages: { root: Root } })
