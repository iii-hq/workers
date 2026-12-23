/**
 * Markdown draws the pictures given in `images`, by the address written in the
 * text: a file of the worker, or a data URI. One it wasn't given stays its alt
 * text. `onOpen(address)` makes each a button.
 */
import { Column, createSignal, defineApp, Image, iii, Markdown, Page, Scroll, Sheet } from '@iii-dev/native-ui'

const TEXT = `## The coupon was counted twice

| Before | After |
| --- | --- |
| ![The total is wrong](shots/before.png) | ![The total is right](shots/after.png) |

The whole flow, recorded: ![Paying with a coupon](shots/pay.mp4)

See the [run](https://acme.test/runs/1042). ![An old diagram](https://acme.test/old.png)`

const shot = (path: string) => ({ fn: 'docs::shots::file', payload: { path } })
const PHONE = { w: 390, h: 844 }

const IMAGES = {
  'shots/before.png': { file: shot('before.png'), ...PHONE },
  'shots/after.png': { file: shot('after.png'), ...PHONE },
  // A recording's still, with a play mark over it.
  'shots/pay.mp4': { file: shot('pay-still.png'), ...PHONE, play: true },
}

function Root() {
  const [open, setOpen] = createSignal<keyof typeof IMAGES | null>(null)
  return (
    <Page title="Markdown">
      <Scroll weight={1}>
        <Column padding={16}>
          <Markdown
            text={TEXT}
            images={IMAGES}
            onOpen={(address) => setOpen(address as keyof typeof IMAGES)}
            onLink={(href) => void iii.openUrl(href)}
          />
        </Column>
      </Scroll>
      <Sheet open={open() !== null} title={open() ?? ''} onDismiss={() => setOpen(null)}>
        <Image file={open() ? IMAGES[open() as keyof typeof IMAGES].file : null} aspect={390 / 844} height={480} zoom />
      </Sheet>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
