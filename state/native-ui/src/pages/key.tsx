/** One key (board S4): its fields, its JSON, and the changes waiting to be saved. */

import {
  Column,
  createSignal,
  IconButton,
  type NodeRef,
  Page,
  Row,
  Scroll,
  Segmented,
  usePage,
} from '@iii-dev/native-ui'
import { useEditor } from '../editor'
import { pages, useLive } from '../live'
import { useScope } from '../scope'
import { copyValue, FIELDS, keyMenu, LastWrites, Notices, SaveBar, ValueBody, WhoListens, WrittenBy } from '../value'

export function KeyPage() {
  useLive()
  const page = usePage()
  const scope = String(page.params.scope ?? '')
  const key = String(page.params.key ?? '')
  const editor = useEditor(pages, scope, key)
  const neighbours = useScope(scope)
  const [as, setAs] = createSignal(FIELDS)
  let more: NodeRef | undefined
  return (
    <Page
      title={key || '(no name)'}
      subtitle={scope || '(no name)'}
      actions={
        <>
          <IconButton testTag="copy" icon="copy" label="Copy the value" onPress={() => copyValue(editor)} />
          <IconButton
            ref={(node) => (more = node)}
            testTag="more"
            icon="ellipsis"
            label="More"
            onPress={() => void keyMenu(more ?? null, editor, () => page.pop())}
          />
        </>
      }
      bottom={<SaveBar editor={editor} />}
    >
      <Scroll weight={1}>
        <Column gap={16} padding={16}>
          <Row align="center" justify="end" gap={12}>
            <WrittenBy editor={editor} />
            <Segmented testTag="as" compact options={['Fields', 'JSON']} selected={as()} onSelect={setAs} />
          </Row>
          <Notices editor={editor} />
          <ValueBody editor={editor} neighbours={neighbours.neighbours()} as={as()} editable />
          <LastWrites editor={editor} />
          <WhoListens editor={editor} />
        </Column>
      </Scroll>
    </Page>
  )
}
