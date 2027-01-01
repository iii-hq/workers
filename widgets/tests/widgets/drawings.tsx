import { Column, Image, Text, TextField } from '@iii-dev/native-ui'

// What a widget doesn't draw, given in a way that the compiler doesn't read.
const props: Record<string, unknown> = {
  file: { ns: 'photos', path: 'summer.jpg' },
  keyboard: 'password',
}

export default function Main() {
  return (
    <Column>
      <Image {...props} />
      <TextField {...props} />
      <Text>drawn</Text>
    </Column>
  )
}
