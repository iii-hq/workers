import { type ReactNode, useState } from 'react'
import { createRoot } from 'react-dom/client'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '../src/components/shadcn/popover'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import { Button } from '../src/components/ui/Button'
import { Checkbox } from '../src/components/ui/Checkbox'
import { ConfirmDialog } from '../src/components/ui/ConfirmDialog'
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
  DialogTrigger,
} from '../src/components/ui/Dialog'
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '../src/components/ui/DropdownMenu'
import { SegmentedControl } from '../src/components/ui/ModeToggle'
import { SearchField } from '../src/components/ui/SearchField'
import { Select } from '../src/components/ui/Select'
import { Switch } from '../src/components/ui/Switch'
import {
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
} from '../src/components/ui/Tabs'
import { ExtensionScopeProvider } from '../src/lib/ui-scope'
import '../src/index.css'

/** What the controls told the page, in order; the spec reads and empties it. */
const said: string[] = []
Object.assign(window, { said })
const say = (what: string) => (value?: unknown) => {
  const plain = value === undefined || typeof value === 'object'
  said.push(plain ? what : `${what} ${value}`)
}

const FRUIT = ['Apple', 'Banana', 'Blueberry', 'Cherry']

function Fruit() {
  const [fruit, setFruit] = useState<string>('Apple')
  return (
    <Select
      aria-label="Fruit"
      value={fruit}
      options={FRUIT.map((name) => ({
        value: name,
        label: name,
        disabled: name === 'Cherry',
      }))}
      onChange={(next) => {
        say('fruit')(next)
        setFruit(next)
      }}
    />
  )
}

function Rename() {
  const [query, setQuery] = useState('')
  const [asks, setAsks] = useState(false)
  return (
    <Dialog onOpenChange={say('dialog')}>
      <DialogTrigger>Rename</DialogTrigger>
      <DialogContent>
        <DialogTitle>Rename chat</DialogTitle>
        <DialogDescription>Only the title.</DialogDescription>
        <SearchField aria-label="Find" value={query} onChange={setQuery} />
        <Fruit />
        <Button onClick={() => setAsks(true)}>Delete</Button>
        <DialogClose>Done</DialogClose>
        <ConfirmDialog
          open={asks}
          onOpenChange={setAsks}
          title="Delete it?"
          confirmLabel="Delete it"
          tone="danger"
          onConfirm={say('deleted')}
        />
      </DialogContent>
    </Dialog>
  )
}

function View() {
  const [view, setView] = useState('list')
  return (
    <SegmentedControl
      variant="radio"
      aria-label="View"
      value={view}
      options={[
        { value: 'list', label: 'List' },
        { value: 'board', label: 'Board' },
        { value: 'graph', label: 'Graph' },
      ]}
      onChange={(next: string) => {
        say('view')(next)
        setView(next)
      }}
    />
  )
}

const CONTROLS: Record<string, ReactNode> = {
  select: <Fruit />,
  menu: (
    <DropdownMenu>
      <DropdownMenuTrigger>Actions</DropdownMenuTrigger>
      <DropdownMenuContent>
        <DropdownMenuItem onSelect={say('open')}>Open</DropdownMenuItem>
        <DropdownMenuItem disabled onSelect={say('move')}>
          Move
        </DropdownMenuItem>
        <DropdownMenuCheckboxItem onCheckedChange={say('pinned')}>
          Pin
        </DropdownMenuCheckboxItem>
        <DropdownMenuItem onSelect={say('delete')}>Delete</DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  ),
  dialog: <Rename />,
  tabs: (
    <Tabs defaultValue="chat" onValueChange={say('tab')}>
      <TabsList>
        <TabsTrigger value="chat">Chat</TabsTrigger>
        <TabsTrigger value="files" disabled>
          Files
        </TabsTrigger>
        <TabsTrigger value="traces">Traces</TabsTrigger>
      </TabsList>
      <TabsContent value="chat">The chat</TabsContent>
      <TabsContent value="traces">The traces</TabsContent>
    </Tabs>
  ),
  form: (
    <form
      onSubmit={(event) => {
        event.preventDefault()
        const sent = new FormData(event.currentTarget)
        say('submit')([...sent.keys()].join('+'))
      }}
    >
      <Switch
        aria-label="Sound"
        name="sound"
        onChange={(event) => say('sound')(event.currentTarget.checked)}
      />
      <Checkbox
        label="Agree"
        name="agree"
        onChange={(event) => say('agree')(event.currentTarget.checked)}
      />
      <Button type="submit">Save</Button>
    </form>
  ),
  popover: (
    <Popover onOpenChange={(open) => say('popover')(open)}>
      <PopoverTrigger>Filter</PopoverTrigger>
      <PopoverContent>
        <input aria-label="Name" />
      </PopoverContent>
    </Popover>
  ),
  segments: <View />,
}

const root = createRoot(document.getElementById('root') as HTMLElement)

/** Draws one control as a worker page gets it, between two plain buttons. */
Object.assign(window, {
  showControl: (name: string) =>
    root.render(
      <TooltipProvider key={name}>
        <div className="flex min-h-dvh flex-col items-start justify-between p-6">
          <button type="button">Before</button>
          <ExtensionScopeProvider scope="shop">
            <div data-iii-ui="shop">{CONTROLS[name]}</div>
          </ExtensionScopeProvider>
          <button type="button" onClick={say('after')}>
            After
          </button>
        </div>
      </TooltipProvider>,
    ),
})
