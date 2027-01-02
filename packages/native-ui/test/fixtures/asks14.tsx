/** An app of catalogue 9 that asks for 14: it orders its List only where that is drawn, and follows all the same. */
import { createList, defineApp, drawsCatalog, List, Text } from '@iii-dev/native-ui'

const source = createList({ key: 'key', items: [{ key: 'b' }, { key: 'a' }] })

function Root() {
  const order = drawsCatalog(14) ? [{ field: 'key' }] : undefined
  return <List follow order={order} source={source} templates={[(row) => <Text text={row.key} />]} />
}

defineApp({ catalog: 9, pages: { root: Root } })
