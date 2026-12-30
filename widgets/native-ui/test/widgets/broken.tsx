import { Column, Text } from '@iii-dev/native-ui'

export default function Main() {
  const first = (): string => {
    throw new Error('no orders in the answer')
  }
  return (
    <Column>
      <Text>{first()}</Text>
    </Column>
  )
}
