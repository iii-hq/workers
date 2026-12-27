/**
 * `shortcuts` are keys for whoever has a keyboard, and `onShortcut(id)` says
 * which was pressed. The app's command palette lists them by their label; a
 * phone shows nothing of them, so each also has a button or a row.
 */
import { Badge, Button, Column, createSignal, defineApp, For, iii, ListRow, Page, Row } from '@iii-dev/native-ui'

const REVIEWS = ['Coupons are counted once', 'A slower retry', 'Receipts in the right language', 'Drop the old cart']

function Root() {
  const [at, setAt] = createSignal(0)
  const [done, setDone] = createSignal<number[]>([])
  const approve = () => {
    setDone((all) => (all.includes(at()) ? all : [...all, at()]))
    void iii.ui.toast(`Approved: ${REVIEWS[at()]}`, 'success')
  }
  return (
    <Page
      title="Reviews"
      shortcuts={[
        { id: 'next', keys: 'j', label: 'Next review' },
        { id: 'previous', keys: 'k', label: 'The review before' },
        { id: 'approve', keys: 'mod+enter', label: 'Approve it' },
      ]}
      onShortcut={(id) => {
        if (id === 'next') setAt((i) => Math.min(REVIEWS.length - 1, i + 1))
        if (id === 'previous') setAt((i) => Math.max(0, i - 1))
        if (id === 'approve') approve()
      }}
      bottom={
        <Row padding={[8, 16]}>
          <Button weight={1} kind="primary" onPress={approve}>
            Approve
          </Button>
        </Row>
      }
    >
      <Column>
        <For each={REVIEWS}>
          {(title, i) => (
            <ListRow
              title={title}
              icon="git-pull-request"
              selected={at() === i()}
              onPress={() => setAt(i())}
              trailing={<Badge visible={done().includes(i())}>approved</Badge>}
            />
          )}
        </For>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
