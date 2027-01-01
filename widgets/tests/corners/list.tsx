import { Button, Column, createList, createSignal, List, Text } from '@iii-dev/native-ui'

const items = createList<{ id: string; name: string }>({ key: 'id' })

export default function Main() {
  const [n, setN] = createSignal(0)
  const add = () => {
    setN(n() + 1)
    items.splice(0, 0, { id: `${n()}`, name: `the ${n()}th` })
  }
  return (
    <Column gap={8}>
      <Button testTag="go" text={`Add ${n()}`} onPress={add} />
      <List
        source={items}
        templates={[(item) => <Text text={item.name} />]}
        header={<Text>{n()} of them</Text>}
      />
    </Column>
  )
}
