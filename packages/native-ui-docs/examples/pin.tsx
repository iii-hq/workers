/**
 * Pin is a note's number as a Canvas draws it on a board, for the list of the
 * notes: a ring for one not sent, a dashed one while it waits, an arc that
 * goes round while somebody works on it, full with a check when it is done.
 */
import { Column, defineApp, For, ListRow, Page, Pin, type PinState } from '@iii-dev/native-ui'

const NOTES: { n: number; state: PinState; text: string; by: string }[] = [
  { n: 1, state: 'done', text: 'The total goes above the button', by: 'Ana · done in round 3' },
  { n: 2, state: 'doing', text: 'Say when the order arrives', by: 'Leo · Mira is on it' },
  { n: 3, state: 'waiting', text: 'A larger map', by: 'Ana · sent' },
  { n: 4, state: 'draft', text: 'Try a darker green', by: 'You · not sent' },
]

function Root() {
  return (
    <Page title="Notes" subtitle="4 on Checkout">
      <Column>
        <For each={NOTES}>
          {(note) => (
            <ListRow
              leading={<Pin n={note.n} state={note.state} hue={note.n === 4 ? 'green' : 'none'} />}
              title={note.text}
              subtitle={note.by}
            />
          )}
        </For>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 7, pages: { root: Root } })
