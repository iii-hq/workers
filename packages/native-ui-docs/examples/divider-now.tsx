/**
 * `Divider now` (catalogue 5) is the line of the present between the rows of a
 * schedule: a chip with the current time, kept current by the host.
 */
import { Column, Divider, defineApp, ListRow, Page } from '@iii-dev/native-ui'

function Root() {
  const now = Date.now()
  return (
    <Page title="Now">
      <Column padding={[8, 0]}>
        <ListRow time={now - 20 * 60_000} title="Nightly report" />
        <Divider now />
        <ListRow time={now + 40 * 60_000} title="Send the invoices" />
      </Column>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
