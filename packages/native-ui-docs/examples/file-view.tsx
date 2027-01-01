/**
 * FileView is one file, whole, in the app's own viewer. The page says
 * which file it is and which version of it; the app reads and draws it.
 */
import { createSignal, defineApp, EmptyState, FileView, Page } from '@iii-dev/native-ui'

const PAPERS = [
  { name: 'invoice-1042.pdf', size: 48_210, version: 'a1' },
  { name: 'orders.csv', size: 940, version: 'b7' },
  { name: 'packing.md', size: 2_100, version: 'c4' },
]

const Root = () => {
  const [at, setAt] = createSignal(0)
  const paper = () => PAPERS[at()]
  return (
    <Page title={paper().name} subtitle={`${at() + 1} of ${PAPERS.length}`}>
      <FileView
        weight={1}
        name={paper().name}
        size={paper().size}
        file={{ fn: 'docs::read', payload: { name: paper().name }, key: paper().version }}
        more={{ before: at() > 0, after: at() < PAPERS.length - 1 }}
        onStep={(by) => setAt(at() + by)}
        none={<EmptyState title="No preview" />}
      />
    </Page>
  )
}

defineApp({ catalog: 12, pages: { root: Root } })
