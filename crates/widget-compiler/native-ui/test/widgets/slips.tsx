import { Button, Column } from '@iii-dev/native-ui'

export default function Main() {
  return (
    <Column>
      <Button
        text="Slip"
        onPress={() => {
          throw new Error('slipped')
        }}
      />
    </Column>
  )
}
