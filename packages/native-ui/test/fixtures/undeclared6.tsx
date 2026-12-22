/** Declares catalogue 5 and uses what catalogue 6 added. */
import {
  Button,
  Chart,
  CodeView,
  Column,
  createList,
  DataGrid,
  Diff,
  defineApp,
  HtmlView,
  Image,
  iii,
  ListRow,
  Markdown,
  Page,
  Scroll,
  Text,
  Timestamp,
  Video,
  Waveform,
} from '../../src/index'

const rows = createList({ key: 'id', items: [{ id: 'a' }] })

defineApp({
  catalog: 5,
  pages: {
    root: () => (
      <Page title="Undeclared" shortcuts={[{ id: 'next', keys: 'j', label: 'Next' }]}>
        <Column>
          <Video label="A recording" />
          <HtmlView label="A report" html="<p>28 orders</p>" />
          <Image src="" region={[0, 0, 1, 1]} />
          <Scroll snap="center">
            <Text>one</Text>
          </Scroll>
          <Markdown text="![](a.png)" images={{ 'a.png': {} }} />
          <DataGrid source={rows} columns={[{ id: 'id', title: 'id' }]} checked={[]} />
          <ListRow title="Count a coupon once" subtitle="1 check failed" subtitleTone="danger" />
          <Timestamp at={0} style="elapsed" size={64} />
          <CodeView text="@@ -1 +1 @@" lineNumbers numbers={[null]} />
          <Diff before="npm" after="pnpm" kind="words" />
          <Chart kind="bar" series={[1]} ahead={[2]} />
          <Waveform source="mic" />
          <Button testTag="chat" text="Ask" onPress={() => void iii.chat.start('Look at #482')} onHold={() => {}} />
          <Button testTag="mic" text="Talk" onPress={() => void iii.mic.start().catch(() => {})} />
        </Column>
      </Page>
    ),
  },
})
