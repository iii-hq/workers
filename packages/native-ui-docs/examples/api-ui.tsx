/**
 * `iii.ui`: toasts (one with an Undo, catalogue 3), an action menu anchored to
 * a node, confirm and prompt dialogs, and focus for a TextField. Each resolves with the answer.
 */
import {
  Button,
  Column,
  createSignal,
  defineApp,
  iii,
  type NodeRef,
  Page,
  Row,
  Scroll,
  Text,
  TextField,
} from '@iii-dev/native-ui'

function Root() {
  const [answer, setAnswer] = createSignal('Answers show up here')
  const [name, setName] = createSignal('')
  let menuButton: NodeRef | undefined
  let field: NodeRef | undefined

  const menu = async () => {
    const i = await iii.ui.actionMenu(menuButton ?? null, {
      title: 'native.js',
      actions: [
        { label: 'Copy the hash', icon: 'copy', hint: 'sha256' },
        { label: 'Wrap lines', icon: 'text-wrap', checked: true },
        { label: 'Delete', icon: 'trash-2', destructive: true },
      ],
    })
    setAnswer(`actionMenu → ${i}${i < 0 ? ' (dismissed)' : ''}`)
  }
  const confirm = async () => {
    const ok = await iii.ui.confirm({
      title: 'Delete the worktree?',
      message: 'feat/native-ui-docs and its 3 uncommitted files.',
      confirm: 'Delete',
      destructive: true,
    })
    setAnswer(`confirm → ${ok}`)
  }
  const prompt = async () => {
    const text = await iii.ui.prompt({
      title: 'Rename the branch',
      initial: 'feat/native-ui-docs',
      placeholder: 'Branch name',
      confirm: 'Rename',
      mono: true,
    })
    setAnswer(`prompt → ${JSON.stringify(text)}`)
  }
  const undo = async () => {
    const tapped = await iii.ui.toast('Archived 3 runs', { action: 'Undo' })
    setAnswer(`toast with an action → ${tapped ? 'Undo tapped' : 'went away'}`)
  }

  return (
    <Page title="iii.ui">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            toast(text, kind)
          </Text>
          <Row gap={8} wrap>
            <Button small onPress={() => iii.ui.toast('Saved')}>
              info
            </Button>
            <Button small onPress={() => iii.ui.toast('Deployed 3 workers', 'success')}>
              success
            </Button>
            <Button small onPress={() => iii.ui.toast('The engine is not reachable', 'error')}>
              error
            </Button>
            <Button small kind="outline" onPress={() => void undo()}>
              With Undo
            </Button>
          </Row>
          <Text role="micro" tone="muted">
            Dialogs
          </Text>
          <Row gap={8} wrap>
            <Button
              ref={(node) => {
                menuButton = node
              }}
              icon="ellipsis"
              onPress={() => void menu()}
            >
              actionMenu
            </Button>
            <Button kind="destructive" onPress={() => void confirm()}>
              confirm
            </Button>
            <Button kind="outline" onPress={() => void prompt()}>
              prompt
            </Button>
          </Row>
          <Text role="code">{answer()}</Text>
          <Text role="micro" tone="muted">
            focus(node)
          </Text>
          <TextField
            ref={(node) => {
              field = node
            }}
            placeholder="Focus me from the button"
            value={name()}
            onChange={setName}
          />
          <Row gap={8}>
            <Button small kind="outline" onPress={() => field && iii.ui.focus(field)}>
              Focus the field
            </Button>
            <Button small kind="ghost" onPress={() => field && iii.ui.focus(field, false)}>
              Blur it
            </Button>
          </Row>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root } })
