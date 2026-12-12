/**
 * Image draws a data URI (PNG, JPEG or WebP; never a URL: the host fetches
 * nothing). `fit` contains or covers its box; `radius` rounds the corners.
 */
import { Box, Card, Column, defineApp, Image, Page, Row, Scroll, Text } from '@iii-dev/native-ui'

/** A 48 × 32 PNG made for this page (455 bytes). */
const SCENE =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAADAAAAAgCAIAAADbtmxLAAABjklEQVR42u2UzUrDQBSFzwu4i08jiCCCCIIIIggiWLWW1p/6Uy3Wol246EJERESKiEjowoULF3kIn+cuXAkNmUxuJjNp4sAshG9V7jnz5U4TTPXIKTB9TU6BmStyCsx2ySkwd0lOgfkOOQUWLsgqP9+TMsZ5LLbJHswmRB/B0jlZQmkToklh+YxsoLEJyQpipUU2MAplBbF6SjYwCmUFsXZMNjAKZQWxfkQ2MAplBbHRJEtobDQpbB6SPZQ2+gi29skqzMY4j+oeOQVqDfpDvMBnjNuARp3KExt8vXFGv+evwkGNSpLw+HzhSFp52tDcpcLEWxHHfzxzklrGTniBf1KlAsSLkT2GjxymNXoGTS3EUGuHcsIXI3u833OYlnSDynKwofY2aUj8c8ViZI/XWw7TSt5g+gikh7zA71QoZKJeYSgWI3sM+pxIS10VvZ7iRCiueTSXzie65MXIHk83nEHfUCUtwgt8pK9Zn090ia2I4x96MmNURR8OiGvOH1bUCYm7bkjhKpTxsMG/kIlfLU1hfMmYz0IAAAAASUVORK5CYII='

function Root() {
  return (
    <Page title="Image">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            fit="cover" (fills the box, crops) and radius={12}
          </Text>
          <Image src={SCENE} fit="cover" height={140} width={-1} radius={12} />
          <Text role="micro" tone="muted">
            fit="contain" (all of it, letterboxed)
          </Text>
          <Card padding={0}>
            <Box height={120} contentAlign="center">
              <Image src={SCENE} fit="contain" height={120} width={-1} />
            </Box>
          </Card>
          <Text role="micro" tone="muted">
            Thumbnails
          </Text>
          <Row gap={8}>
            <Image src={SCENE} fit="cover" width={64} height={64} radius={8} />
            <Image src={SCENE} fit="cover" width={64} height={64} radius={32} />
            <Column weight={1} gap={2}>
              <Text role="strong">landscape.png</Text>
              <Text role="small" tone="muted">
                48 × 32, 455 bytes
              </Text>
            </Column>
          </Row>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
