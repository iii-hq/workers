/** Declares catalogue 6 and uses what catalogue 7 added. */
import { Blocks, Button, Canvas, Column, Compare, defineApp, HtmlView, iii, Pin } from '../../src/index'

const file = { fn: 'demo::file', key: 'k1' }

defineApp({
  catalog: 6,
  pages: {
    root: () => (
      <Column>
        <Canvas label="Checkout, 1 screen" boards={[{ id: 'cart', x: 0, y: 0, w: 390, h: 844 }]} />
        <Compare label="Payment" before={file} after={file} />
        <Blocks label="1 of 2 is drawn" items={[{}, { state: 'todo' }]} />
        <Pin n={1} />
        <HtmlView
          label="Checkout"
          html="<p>28 orders</p>"
          page={{ w: 390 }}
          resize={{ min: 320, max: 1440 }}
          fold
          cover={file}
          onFrame={() => {}}
          onEnd={() => {}}
        />
        <Button
          testTag="copy"
          text="Copy"
          onPress={() => void iii.clipboard.writeFile(file, 'image').catch(() => {})}
        />
        <Button
          testTag="share"
          text="Share"
          onPress={() => void iii.share({ file, filename: 'cart.png' }).catch(() => {})}
        />
        <Button
          testTag="save"
          text="Save"
          onPress={() => void iii.saveFile({ file, filename: 'cart.png' }).catch(() => {})}
        />
      </Column>
    ),
  },
})
