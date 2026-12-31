// @vitest-environment jsdom

/**
 * Holds `chosenSelector` to the parts: a style finds the chosen one of any
 * part with it, however that part says "chosen".
 */
import { chosenSelector } from '@iii-dev/console-ui/part-names'
import { act, type ReactElement } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it } from 'vitest'
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from '@/components/shadcn/select'
import {
  Tabs as FilledTabs,
  TabsList as FilledTabsList,
  TabsTrigger as FilledTabsTrigger,
} from '@/components/shadcn/tabs'
import { Chip } from '@/components/ui/Chip'
import { List, ListItem } from '@/components/ui/List'
import { SegmentedControl } from '@/components/ui/ModeToggle'
import { SheetOptionList } from '@/components/ui/SheetNavigation'
import { Card } from '@/components/ui/Surface'
import { Table, TableBody, TableCell, TableRow } from '@/components/ui/Table'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/Tabs'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let cleanup = () => {}
afterEach(() => cleanup())

async function render(element: ReactElement) {
  const container = document.createElement('div')
  document.body.appendChild(container)
  const root = createRoot(container)
  await act(async () => root.render(element))
  cleanup = () => {
    act(() => root.unmount())
    container.remove()
  }
}

const none = () => {}
const options = [
  { value: 'yes', label: 'yes' },
  { value: 'no', label: 'no' },
]

/** Each draws a chosen "yes" and a "no" beside it. */
const parts: Record<string, ReactElement> = {
  'list.item': (
    <List>
      <ListItem selected label="yes" />
      <ListItem label="no" />
    </List>
  ),
  chip: (
    <>
      <Chip selected>yes</Chip>
      <Chip>no</Chip>
    </>
  ),
  card: (
    <>
      <Card selected>yes</Card>
      <Card>no</Card>
    </>
  ),
  'table.row': (
    <Table>
      <TableBody>
        <TableRow selected>
          <TableCell>yes</TableCell>
        </TableRow>
        <TableRow>
          <TableCell>no</TableCell>
        </TableRow>
      </TableBody>
    </Table>
  ),
  'segmented.item': (
    <SegmentedControl value="yes" onChange={none} options={options} />
  ),
  'tabs.tab': (
    <Tabs value="yes">
      <TabsList>
        <TabsTrigger value="yes">yes</TabsTrigger>
        <TabsTrigger value="no">no</TabsTrigger>
      </TabsList>
    </Tabs>
  ),
  'tabs.tab, filled': (
    <FilledTabs value="yes">
      <FilledTabsList>
        <FilledTabsTrigger value="yes">yes</FilledTabsTrigger>
        <FilledTabsTrigger value="no">no</FilledTabsTrigger>
      </FilledTabsList>
    </FilledTabs>
  ),
  'menu.radio-item': (
    <DropdownMenu open>
      <DropdownMenuTrigger>open</DropdownMenuTrigger>
      <DropdownMenuContent>
        <DropdownMenuRadioGroup value="yes">
          <DropdownMenuRadioItem value="yes">yes</DropdownMenuRadioItem>
          <DropdownMenuRadioItem value="no">no</DropdownMenuRadioItem>
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  ),
  'menu.checkbox-item': (
    <DropdownMenu open>
      <DropdownMenuTrigger>open</DropdownMenuTrigger>
      <DropdownMenuContent>
        <DropdownMenuCheckboxItem checked>yes</DropdownMenuCheckboxItem>
        <DropdownMenuCheckboxItem checked={false}>no</DropdownMenuCheckboxItem>
      </DropdownMenuContent>
    </DropdownMenu>
  ),
  'select.item': (
    <Select open value="yes">
      <SelectTrigger>open</SelectTrigger>
      <SelectContent>
        <SelectItem value="yes">yes</SelectItem>
        <SelectItem value="no">no</SelectItem>
      </SelectContent>
    </Select>
  ),
  'sheet.item': (
    <SheetOptionList value="yes" onChange={none} options={options} />
  ),
  // A navigation being searched: the arrow keys are on "no".
  'nav.item': (
    <div role="listbox" tabIndex={-1}>
      <div
        role="option"
        tabIndex={-1}
        data-iii-part="nav.item"
        aria-current="page"
        aria-selected="false"
      >
        yes
      </div>
      <div
        role="option"
        tabIndex={-1}
        data-iii-part="nav.item"
        aria-selected="true"
      >
        no
      </div>
    </div>
  ),
}

describe('chosenSelector', () => {
  for (const [name, element] of Object.entries(parts)) {
    it(`finds the chosen one of ${name}, and only that`, async () => {
      await render(element)
      const part = `[data-iii-part="${name.split(',')[0]}"]`
      const text = (selector: string) =>
        [...document.querySelectorAll(selector)].map((el) => el.textContent)
      expect(text(part)).toEqual(['yes', 'no'])
      expect(text(`${part}${chosenSelector}`)).toEqual(['yes'])
    })
  }
})
