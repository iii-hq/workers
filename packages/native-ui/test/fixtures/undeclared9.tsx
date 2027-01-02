/** Declares nothing, never asks what the app draws, and uses what catalogue 9 added. */
import { Column, defineApp, Image, RemoteScreen } from '../../src/index'

defineApp({
  pages: {
    root: () => (
      <Column>
        <RemoteScreen session="s1" foot={64} mark={[0, 0, 0.5, 0.5]} onDrag={() => {}} />
        <Image mark={[0, 0, 0.5, 0.5]} />
      </Column>
    ),
  },
})
