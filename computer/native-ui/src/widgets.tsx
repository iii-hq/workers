import { Column, defineWidget, Show, Text, useWidget, Widget } from '@iii-dev/native-ui'
import { MINUTE } from './model/words'
import { nameOf, useComputers, usePicture, wall } from './store'
import { StateLine, Thumb } from './ui'

export const one = defineWidget({
  title: 'On a computer',
  icon: 'monitor',
  blurb: 'The computer in use, and what it is doing.',
  sizes: ['S', 'L'],
  size: 'L',
  view: () => {
    useComputers()
    const widget = useWidget()
    const main = () => wall()[0]
    const picture = usePicture(main, MINUTE)
    return (
      <Widget>
        <Show when={main()} fallback={<Text tone="muted">None is open</Text>}>
          {(s) => (
            <Column gap={8}>
              <Thumb of={s()} picture={picture()} width={widget.box().w} />
              <Text role="strong">{nameOf(s())}</Text>
              <StateLine of={s()} />
            </Column>
          )}
        </Show>
      </Widget>
    )
  },
})
