/** A page that breaks as soon as something is on its way: what became of that is told all the same (leaving.test.ts). */
import { Button, Column, defineApp, Page, Text } from '@iii-dev/native-ui'
import { change, isBusy, resume } from '../src/change'
import { HoldButton } from '../src/ui/parts'

const breaks = (when: boolean) => {
  if (when) throw new Error('it broke')
  return 'whole'
}
const act = (what: string) =>
  change({
    key: 'it',
    about: what,
    not: `Couldn’t do ${what}`,
    send: (write) => write(what, '/it'),
    done: () => `${what} is done`,
    see: 'it',
  })
// As every page of the app does; until then all is busy.
resume(() => async () => null)
defineApp({
  pages: {
    root: () => (
      <Page title="it">
        <Column>
          <Text>{breaks(isBusy('it'))}</Text>
          <Button testTag="press" onPress={() => void act('a press')}>
            Press
          </Button>
          <HoldButton testTag="hold" production what={['a hold']} send={act} onSent={() => breaks(true)}>
            Hold
          </HoldButton>
        </Column>
      </Page>
    ),
  },
})
