/** A new project, a modal card: its name and its colour. Create leaves through `nav.pop({id})`. */

import {
  Blocks,
  Button,
  Column,
  createSignal,
  type Hue,
  Page,
  Scroll,
  Text,
  TextField,
  usePage,
} from '@iii-dev/native-ui'
import { kanban } from '../api'
import { load, madeProject, online, readable, toast } from '../state'

/** Amber says "waits for you" and green "in time": no project is in one of them. */
const COLORS: { id: Hue; label: string }[] = [
  { id: 'blue', label: 'Blue' },
  { id: 'purple', label: 'Purple' },
  { id: 'teal', label: 'Teal' },
  { id: 'rose', label: 'Rose' },
  { id: 'none', label: 'Grey' },
]

export function NewProjectPage() {
  const page = usePage()
  const [name, setName] = createSignal('')
  const [color, setColor] = createSignal<Hue>('blue')
  const [creating, setCreating] = createSignal(false)
  const ready = () => online() && !!name().trim() && !creating()

  const create = async () => {
    if (!ready()) return
    setCreating(true)
    try {
      const project = await kanban.createProject({
        name: name().trim(),
        ...(color() === 'none' ? {} : { color: color() }),
      })
      // The header names it from the board; made it is, whether or not that can be read now.
      madeProject(project)
      await load(true)
      page.pop({ id: project.id })
    } catch (err) {
      toast(`Couldn't create the project: ${readable(err)}`, 'error')
    } finally {
      setCreating(false)
    }
  }

  return (
    <Page
      testTag="new-project-page"
      title="New project"
      bottom={
        <Button
          testTag="create-project"
          kind="primary"
          padding={[8, 12]}
          loading={creating()}
          enabled={ready()}
          onPress={() => void create()}
        >
          Create project
        </Button>
      }
    >
      <Scroll>
        <Column gap={16} padding={[8, 12]}>
          <TextField
            testTag="project-name"
            label="Name"
            value={name()}
            onChange={setName}
            onSubmit={() => void create()}
            autofocus
            imeAction="done"
            placeholder="What it will be called"
          />
          <Column gap={8}>
            <Text role="small" tone="secondary">
              Color
            </Text>
            <Blocks
              testTag="project-color"
              label={`Color: ${COLORS.find((c) => c.id === color())?.label}`}
              size="square"
              side={32}
              hue="none"
              items={COLORS.map((c) => ({ id: c.id, hue: c.id, label: c.label }))}
              selected={color()}
              onSelect={(id: string) => setColor(id as Hue)}
            />
          </Column>
        </Column>
      </Scroll>
    </Page>
  )
}
