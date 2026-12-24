/** Catalogue 7, a page at a width of its own, and where the screen bends. */
import { Button, createSignal, defineApp, HtmlView, iii, Page, type PageSize, Text } from '@iii-dev/native-ui'

function Root() {
  const [page, setPage] = createSignal<PageSize | null>({ w: 390, h: 844, radius: 24 })
  const [said, setSaid] = createSignal('')
  return (
    <Page
      title="Checkout"
      subtitle={iii.env.hinge ? `bends at ${iii.env.hinge.at}, ${iii.env.hinge.size} wide` : 'flat'}
      actions={
        <>
          <Button testTag="phone" text="Phone" onPress={() => setPage({ w: 390, h: 844, radius: 24 })} />
          <Button testTag="tall" text="Computer" onPress={() => setPage({ w: 1440 })} />
          <Button testTag="box" text="As the box" onPress={() => setPage(null)} />
        </>
      }
    >
      <HtmlView
        testTag="page"
        weight={1}
        label="Checkout, playing"
        src={{ fn: 'demo::file', payload: { path: 'cart.html' }, key: 'h1' }}
        cover={{ fn: 'demo::file', payload: { path: 'cart.webp' }, key: 'c1' }}
        page={page()}
        resize={{
          min: 320,
          max: 1440,
          stops: [
            { w: 390, h: 844, label: 'Phone' },
            { w: 851, h: 882, label: 'Unfolded' },
            { w: 1440, label: 'Computer' },
          ],
        }}
        fold={iii.env.hinge !== null}
        onReady={() => setSaid('ready')}
        onFrame={(w, h, scale) => setSaid(`frame ${w} ${h} ${scale}`)}
        onEnd={(w, h) => setSaid(`end ${w} ${h}`)}
      />
      <Text testTag="said">{said()}</Text>
    </Page>
  )
}

defineApp({ catalog: 7, pages: { root: Root } })
