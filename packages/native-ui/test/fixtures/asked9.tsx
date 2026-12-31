/** Asks what the app draws, and still puts in a page what only a widget's view uses. */
import { Column, defineApp, iii, RemoteScreen, Text, Widget } from '../../src/index'

defineApp({
  pages: {
    root: () => (
      <Column>
        <Text>{`${iii.env.catalog}`}</Text>
        <RemoteScreen session="s1" foot={64} />
        <Widget />
      </Column>
    ),
  },
})
