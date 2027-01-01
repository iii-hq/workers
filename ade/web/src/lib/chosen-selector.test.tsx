// @vitest-environment jsdom

/**
 * Holds `chosenSelector` to the shared parts: a style finds the chosen one
 * with it, however the part says "chosen".
 */
import { chosenSelector } from '@iii-dev/console-ui/part-names'
import { act, type ReactElement } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it } from 'vitest'
import { Checkbox } from '@/components/shadcn/checkbox'
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { RadioGroup, RadioGroupItem } from '@/components/shadcn/radio-group'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from '@/components/shadcn/select'
import { Switch } from '@/components/shadcn/switch'
import {
  Table as ShadcnTable,
  TableBody as ShadcnTableBody,
  TableCell as ShadcnTableCell,
  TableRow as ShadcnTableRow,
} from '@/components/shadcn/table'
import {
  Tabs as FilledTabs,
  TabsList as FilledTabsList,
  TabsTrigger as FilledTabsTrigger,
} from '@/components/shadcn/tabs'
import { Toggle } from '@/components/shadcn/toggle'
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
  'table.row, the plain one': (
    <ShadcnTable>
      <ShadcnTableBody>
        <ShadcnTableRow data-state="selected">
          <ShadcnTableCell>yes</ShadcnTableCell>
        </ShadcnTableRow>
        <ShadcnTableRow>
          <ShadcnTableCell>no</ShadcnTableCell>
        </ShadcnTableRow>
      </ShadcnTableBody>
    </ShadcnTable>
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
  'sheet.radio-item': (
    <SheetOptionList value="yes" onChange={none} options={options} />
  ),
  toggle: (
    <>
      <Toggle pressed>yes</Toggle>
      <Toggle pressed={false}>no</Toggle>
    </>
  ),
  radio: (
    <RadioGroup value="yes">
      <RadioGroupItem value="yes" aria-label="yes" />
      <RadioGroupItem value="no" aria-label="no" />
    </RadioGroup>
  ),
  checkbox: (
    <>
      <Checkbox checked aria-label="yes" />
      <Checkbox checked={false} aria-label="no" />
    </>
  ),
  switch: (
    <>
      <Switch checked aria-label="yes" />
      <Switch checked={false} aria-label="no" />
    </>
  ),
  // As the settings, the engines and the workers write it. A navigation being searched: the arrow keys are on "no".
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
        [...document.querySelectorAll(selector)].map(
          (el) => el.getAttribute('aria-label') ?? el.textContent,
        )
      expect(text(part)).toEqual(['yes', 'no'])
      expect(text(`${part}${chosenSelector}`)).toEqual(['yes'])
    })
  }
})
