/**
 * Diff says what changed between `before` and `after`, found by the host:
 * a line per change (`inline`, the first `max`, then how many more) or a
 * `block`. A value not given is "not set" (created, deleted); null is JSON's.
 */
import { Column, Diff, defineApp, Page, Scroll, Text } from '@iii-dev/native-ui'

const BEFORE = { status: 'pending', total: 189.9, rollout: 10, customer: { city: 'Recife' }, tags: ['new'] }
const AFTER = { status: 'paid', total: 175.5, rollout: 25, customer: { city: 'Olinda' }, tags: ['new', 'vip'] }

function Root() {
  return (
    <Page title="Diff">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            Inline: the first three, then how many more
          </Text>
          <Diff before={BEFORE} after={AFTER} />
          <Text role="micro" tone="muted">
            A block, all of them
          </Text>
          <Diff before={BEFORE} after={AFTER} kind="block" max={0} />
          <Text role="micro" tone="muted">
            Only what is in customer; a key created; a key deleted
          </Text>
          <Diff before={BEFORE} after={AFTER} path={['customer']} />
          <Diff after={{ id: 'sess_84f2', user: 'ana' }} />
          <Diff before={{ id: 'sess_84f2', user: 'ana' }} kind="block" />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
