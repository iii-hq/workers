/**
 * EmptyState fills a page or a list that has nothing to show: an `icon`, a
 * `title`, a `description`, and buttons in its `actions` slot.
 */
import {
  Button,
  Card,
  Column,
  createSignal,
  defineApp,
  EmptyState,
  For,
  IconButton,
  ListRow,
  Page,
  Show,
} from '@iii-dev/native-ui'

function Root() {
  const [projects, setProjects] = createSignal<string[]>([])
  const add = () => setProjects([...projects(), `Project ${projects().length + 1}`])
  return (
    <Page title="EmptyState" actions={<IconButton icon="plus" label="New project" onPress={add} />}>
      <Show
        when={projects().length > 0}
        fallback={
          <EmptyState
            weight={1}
            icon="folder-open"
            title="No projects yet"
            description="A project groups the worktrees and the agents of one repository."
            actions={
              <Button kind="primary" icon="folder-plus" onPress={add}>
                New project
              </Button>
            }
          />
        }
      >
        <Column gap={8} padding={16}>
          <For each={projects()}>
            {(name) => (
              <Card padding={0}>
                <ListRow icon="folder" title={name} chevron />
              </Card>
            )}
          </For>
          <Button kind="ghost" icon="trash-2" onPress={() => setProjects([])}>
            Clear
          </Button>
        </Column>
      </Show>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
