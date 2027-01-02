/** What the iii app that runs this one draws, in order or before its turn, and what it brings to the device. */
import {
  Button,
  Column,
  createList,
  createSignal,
  defineApp,
  drawsCatalog,
  iii,
  List,
  type NodeRef,
  Text,
} from '@iii-dev/native-ui'

function Root() {
  const [said, setSaid] = createSignal('')
  const source = createList({ key: 'key', items: [{ key: 'a' }] })
  let list: NodeRef | undefined
  const tries = async (what: () => Promise<boolean>) => {
    try {
      setSaid(String(await what()))
    } catch (err) {
      const { code, message } = err as { code: string; message: string }
      setSaid(`${code}: ${message}`)
    }
  }
  const brings = (tag: string, asks: string, files?: readonly string[]) => (
    <Button testTag={tag} onPress={() => tries(() => iii.openUrl(`iii://${iii.app.ns}/week/${asks}`, { files }))}>
      {tag}
    </Button>
  )
  return (
    <Column>
      <Text testTag="draws" text={[9, 12, 13, 14].map((n) => `${n} ${drawsCatalog(n) ? 'yes' : 'no'}`).join(', ')} />
      <Text testTag="said" text={said()} />
      <List ref={list} source={source} templates={[(row) => <Text text={row.key} />]} />
      <Button testTag="reveal" onPress={() => tries(() => iii.ui.reveal(list as NodeRef, 'a'))}>
        Show it
      </Button>
      {brings('open', 'plan.pdf?open=app')}
      {brings('as', 'plan%3F.pdf?save=as')}
      {brings('several', '?save=downloads', ['a.pdf', 'b.pdf'])}
      {brings('none', '?save=downloads', [])}
      {brings('elsewhere', '?save=downloads', ['../a.pdf'])}
      {brings('as-several', '?save=as', ['a.pdf'])}
      {brings('file-of-files', 'plan.pdf?save=downloads', ['a.pdf'])}
      {brings('whole-folder', '?save=downloads')}
      <Button
        testTag="late"
        onPress={() => setTimeout(() => tries(() => iii.openUrl(`iii://${iii.app.ns}/a.pdf?save=downloads`)), 6000)}
      >
        Later
      </Button>
    </Column>
  )
}

defineApp({ pages: { root: Root } })
