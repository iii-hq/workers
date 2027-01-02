/**
 * Drift guards for the `@iii-dev/console-ui` workspace package
 * (packages/console-ui) — the hand-modeled compile-time surface worker UI
 * projects link against, whose runtime is this SPA via the
 * `/vendor/console-ui.js` shim.
 *
 * Two ways they can drift, both pinned here:
 *
 * 1. TYPE-LEVEL (checked by `tsc -b`, this file lives under src/): every
 *    component export the package declares must be satisfied by the real
 *    console component — a declared prop the real component stopped
 *    accepting, or a new required prop the declaration lacks, fails the
 *    console build.
 * 2. NAME-LEVEL (vitest): the curated `components` record, the package's
 *    component-names manifest (which generates the shim's named exports),
 *    and the conformance map below must all agree exactly.
 */

import { readFileSync } from 'node:fs'
import type * as ConsoleUi from '@iii-dev/console-ui'
import componentNames from '@iii-dev/console-ui/component-names'
import tokenNames from '@iii-dev/console-ui/token-names'
import uiClasses, { uiClassNames } from '@iii-dev/console-ui/ui-classes'
import { compile } from 'tailwindcss'
import { describe, expect, expectTypeOf, it } from 'vitest'
import { DirectoryPicker } from '@/components/chat/DirectoryPicker'
import { ModelPicker } from '@/components/chat/ModelPicker'
import { ProjectDot as ProjectFolder } from '@/components/projects/ProjectDot'
import { SecretKeyField } from '@/components/secrets/SecretKeyField'
import {
  Avatar as ShadcnAvatar,
  AvatarFallback as ShadcnAvatarFallback,
  AvatarGroup as ShadcnAvatarGroup,
  AvatarGroupCount as ShadcnAvatarGroupCount,
  AvatarImage as ShadcnAvatarImage,
} from '@/components/shadcn/avatar'
import { Badge as ShadcnBadge } from '@/components/shadcn/badge'
import { Button as ShadcnButton } from '@/components/shadcn/button'
import {
  Card as ShadcnCard,
  CardAction as ShadcnCardAction,
  CardContent as ShadcnCardContent,
  CardDescription as ShadcnCardDescription,
  CardFooter as ShadcnCardFooter,
  CardHeader as ShadcnCardHeader,
  CardTitle as ShadcnCardTitle,
} from '@/components/shadcn/card'
import { Checkbox as ShadcnCheckbox } from '@/components/shadcn/checkbox'
import {
  Dialog as ShadcnDialog,
  DialogClose as ShadcnDialogClose,
  DialogContent as ShadcnDialogContent,
  DialogDescription as ShadcnDialogDescription,
  DialogFooter as ShadcnDialogFooter,
  DialogHeader as ShadcnDialogHeader,
  DialogTitle as ShadcnDialogTitle,
  DialogTrigger as ShadcnDialogTrigger,
} from '@/components/shadcn/dialog'
import {
  DropdownMenu as ShadcnDropdownMenu,
  DropdownMenuCheckboxItem as ShadcnDropdownMenuCheckboxItem,
  DropdownMenuContent as ShadcnDropdownMenuContent,
  DropdownMenuGroup as ShadcnDropdownMenuGroup,
  DropdownMenuItem as ShadcnDropdownMenuItem,
  DropdownMenuLabel as ShadcnDropdownMenuLabel,
  DropdownMenuRadioGroup as ShadcnDropdownMenuRadioGroup,
  DropdownMenuRadioItem as ShadcnDropdownMenuRadioItem,
  DropdownMenuSeparator as ShadcnDropdownMenuSeparator,
  DropdownMenuShortcut as ShadcnDropdownMenuShortcut,
  DropdownMenuSub as ShadcnDropdownMenuSub,
  DropdownMenuSubContent as ShadcnDropdownMenuSubContent,
  DropdownMenuSubTrigger as ShadcnDropdownMenuSubTrigger,
  DropdownMenuTrigger as ShadcnDropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { Input as ShadcnInput } from '@/components/shadcn/input'
import {
  Kbd as ShadcnKbd,
  KbdGroup as ShadcnKbdGroup,
} from '@/components/shadcn/kbd'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { Progress as ShadcnProgress } from '@/components/shadcn/progress'
import {
  Select as ShadcnSelect,
  SelectContent as ShadcnSelectContent,
  SelectGroup as ShadcnSelectGroup,
  SelectItem as ShadcnSelectItem,
  SelectLabel as ShadcnSelectLabel,
  SelectSeparator as ShadcnSelectSeparator,
  SelectTrigger as ShadcnSelectTrigger,
  SelectValue as ShadcnSelectValue,
} from '@/components/shadcn/select'
import { Separator } from '@/components/shadcn/separator'
import { Skeleton as ShadcnSkeleton } from '@/components/shadcn/skeleton'
import { Switch as ShadcnSwitch } from '@/components/shadcn/switch'
import {
  Table as ShadcnTable,
  TableBody as ShadcnTableBody,
  TableCell as ShadcnTableCell,
  TableHead as ShadcnTableHead,
  TableHeader as ShadcnTableHeader,
  TableRow as ShadcnTableRow,
} from '@/components/shadcn/table'
import {
  Tabs as ShadcnTabs,
  TabsContent as ShadcnTabsContent,
  TabsList as ShadcnTabsList,
  TabsTrigger as ShadcnTabsTrigger,
} from '@/components/shadcn/tabs'
import { Textarea as ShadcnTextarea } from '@/components/shadcn/textarea'
import { Toggle } from '@/components/shadcn/toggle'
import {
  Tooltip as ShadcnTooltip,
  TooltipContent as ShadcnTooltipContent,
  TooltipTrigger as ShadcnTooltipTrigger,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { ActionLine, MetaRow } from '@/components/ui/ActivityMetadata'
import { AnnotationLayer, AnnotationList } from '@/components/ui/Annotations'
import { AnsiText } from '@/components/ui/AnsiText'
import { Badge } from '@/components/ui/Badge'
import {
  BottomSheet,
  BottomSheetClose,
  BottomSheetContent,
  BottomSheetDescription,
  BottomSheetTitle,
  BottomSheetTrigger,
} from '@/components/ui/BottomSheet'
import { Breadcrumb } from '@/components/ui/Breadcrumb'
import { Button } from '@/components/ui/Button'
import { Checkbox } from '@/components/ui/Checkbox'
import { Chip } from '@/components/ui/Chip'
import { CodeEditor } from '@/components/ui/CodeEditor'
import {
  CollapsibleCard,
  CollapsibleCardContent,
  CollapsibleCardTrigger,
} from '@/components/ui/CollapsibleCard'
import { ConfirmDialog, useConfirm } from '@/components/ui/ConfirmDialog'
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
  DialogTrigger,
} from '@/components/ui/Dialog'
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from '@/components/ui/DropdownMenu'
import { EmptyState } from '@/components/ui/EmptyState'
import { ErrorBoundary } from '@/components/ui/ErrorBoundary'
import { Eyebrow } from '@/components/ui/Eyebrow'
import { FileDiff } from '@/components/ui/FileDiff'
import { IconButton } from '@/components/ui/IconButton'
import { ImageThumbnailButton, ImageViewer } from '@/components/ui/ImageViewer'
import { Input } from '@/components/ui/Input'
import { Kbd } from '@/components/ui/Kbd'
import { KeyCombo } from '@/components/ui/KeyCombo'
import { List, ListGroup, ListGroupLabel, ListItem } from '@/components/ui/List'
import { LiveBadge } from '@/components/ui/LiveBadge'
import { LiveRegion } from '@/components/ui/LiveRegion'
import { MarkdownPreview } from '@/components/ui/MarkdownPreview'
import { SegmentedControl } from '@/components/ui/ModeToggle'
import {
  PageBody,
  PageHeader,
  PageMain,
  PageShell,
  PageSidebar,
} from '@/components/ui/PageChrome'
import { Pressable } from '@/components/ui/Pressable'
import { RawValueInput } from '@/components/ui/RawValueInput'
import { SearchField } from '@/components/ui/SearchField'
import { Select } from '@/components/ui/Select'
import { Selector } from '@/components/ui/Selector'
import {
  SettingsField,
  SettingsList,
  SettingsRow,
  SettingsSection,
} from '@/components/ui/Settings'
import { SettingsDeck } from '@/components/ui/SettingsDeck'
import { Skeleton } from '@/components/ui/Skeleton'
import { StatusDot } from '@/components/ui/StatusDot'
import { StatusPanel } from '@/components/ui/StatusPanel'
import {
  Card,
  CardBody,
  CardHeader,
  CardHighlight,
  Panel,
  PanelBody,
  PanelHeader,
} from '@/components/ui/Surface'
import { Switch } from '@/components/ui/Switch'
import {
  Table,
  TableBody,
  TableCaption,
  TableCell,
  TableFooter,
  TableFrame,
  TableHead,
  TableHeader,
  TableRow,
  TableViewport,
} from '@/components/ui/Table'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/Tabs'
import { TerminalCommandLine } from '@/components/ui/TerminalCommandLine'
import { TerminalStream } from '@/components/ui/TerminalStream'
import { StatusBar, Toolbar } from '@/components/ui/Toolbar'
import { Wordmark } from '@/components/ui/Wordmark'
import { components } from '@/lib/console-api'
import { Markdown } from '@/lib/markdown'
import { CodeHighlight, JsonHighlight } from '@/lib/syntax'
import { WorkerConfigurationDialog } from '@/pages/Workers/components/WorkerConfigurationDialog'
import { WorkerConfigurationPanel } from '@/pages/Workers/components/WorkerConfigurationPanel'
import type {
  DecisionChatHandle,
  DecisionChatRequest,
  Host,
} from '@/types/injectable-ui'

/**
 * The type-level check: assigning each real component to the package's
 * declared type errors if the declaration drifts. Also the completeness
 * check's data — its keys must equal the manifest.
 */
const conformance: {
  ActionLine: typeof ConsoleUi.ActionLine
  AnnotationLayer: typeof ConsoleUi.AnnotationLayer
  AnnotationList: typeof ConsoleUi.AnnotationList
  AnsiText: typeof ConsoleUi.AnsiText
  Badge: typeof ConsoleUi.Badge
  BottomSheet: typeof ConsoleUi.BottomSheet
  BottomSheetClose: typeof ConsoleUi.BottomSheetClose
  BottomSheetContent: typeof ConsoleUi.BottomSheetContent
  BottomSheetDescription: typeof ConsoleUi.BottomSheetDescription
  BottomSheetTitle: typeof ConsoleUi.BottomSheetTitle
  BottomSheetTrigger: typeof ConsoleUi.BottomSheetTrigger
  Breadcrumb: typeof ConsoleUi.Breadcrumb
  Button: typeof ConsoleUi.Button
  Eyebrow: typeof ConsoleUi.Eyebrow
  Kbd: typeof ConsoleUi.Kbd
  KeyCombo: typeof ConsoleUi.KeyCombo
  LiveRegion: typeof ConsoleUi.LiveRegion
  MetaRow: typeof ConsoleUi.MetaRow
  SearchField: typeof ConsoleUi.SearchField
  SecretKeyField: typeof ConsoleUi.SecretKeyField
  StatusBar: typeof ConsoleUi.StatusBar
  Toolbar: typeof ConsoleUi.Toolbar
  Card: typeof ConsoleUi.Card
  CardBody: typeof ConsoleUi.CardBody
  CardHighlight: typeof ConsoleUi.CardHighlight
  CardHeader: typeof ConsoleUi.CardHeader
  Checkbox: typeof ConsoleUi.Checkbox
  Chip: typeof ConsoleUi.Chip
  CodeEditor: typeof ConsoleUi.CodeEditor
  CodeHighlight: typeof ConsoleUi.CodeHighlight
  CollapsibleCard: typeof ConsoleUi.CollapsibleCard
  CollapsibleCardContent: typeof ConsoleUi.CollapsibleCardContent
  CollapsibleCardTrigger: typeof ConsoleUi.CollapsibleCardTrigger
  ConfirmDialog: typeof ConsoleUi.ConfirmDialog
  Dialog: typeof ConsoleUi.Dialog
  DialogClose: typeof ConsoleUi.DialogClose
  DialogContent: typeof ConsoleUi.DialogContent
  DialogDescription: typeof ConsoleUi.DialogDescription
  DialogTitle: typeof ConsoleUi.DialogTitle
  DialogTrigger: typeof ConsoleUi.DialogTrigger
  DropdownMenu: typeof ConsoleUi.DropdownMenu
  DropdownMenuCheckboxItem: typeof ConsoleUi.DropdownMenuCheckboxItem
  DropdownMenuContent: typeof ConsoleUi.DropdownMenuContent
  DropdownMenuGroup: typeof ConsoleUi.DropdownMenuGroup
  DropdownMenuItem: typeof ConsoleUi.DropdownMenuItem
  DropdownMenuLabel: typeof ConsoleUi.DropdownMenuLabel
  DropdownMenuRadioGroup: typeof ConsoleUi.DropdownMenuRadioGroup
  DropdownMenuRadioItem: typeof ConsoleUi.DropdownMenuRadioItem
  DropdownMenuSeparator: typeof ConsoleUi.DropdownMenuSeparator
  DropdownMenuSub: typeof ConsoleUi.DropdownMenuSub
  DropdownMenuSubContent: typeof ConsoleUi.DropdownMenuSubContent
  DropdownMenuSubTrigger: typeof ConsoleUi.DropdownMenuSubTrigger
  DropdownMenuTrigger: typeof ConsoleUi.DropdownMenuTrigger
  EmptyState: typeof ConsoleUi.EmptyState
  ErrorBoundary: typeof ConsoleUi.ErrorBoundary
  FileDiff: typeof ConsoleUi.FileDiff
  IconButton: typeof ConsoleUi.IconButton
  ImageThumbnailButton: typeof ConsoleUi.ImageThumbnailButton
  ImageViewer: typeof ConsoleUi.ImageViewer
  Input: typeof ConsoleUi.Input
  JsonHighlight: typeof ConsoleUi.JsonHighlight
  List: typeof ConsoleUi.List
  ListGroup: typeof ConsoleUi.ListGroup
  ListGroupLabel: typeof ConsoleUi.ListGroupLabel
  ListItem: typeof ConsoleUi.ListItem
  Markdown: typeof ConsoleUi.Markdown
  MarkdownPreview: typeof ConsoleUi.MarkdownPreview
  ModelPicker: typeof ConsoleUi.ModelPicker
  PageBody: typeof ConsoleUi.PageBody
  PageHeader: typeof ConsoleUi.PageHeader
  PageMain: typeof ConsoleUi.PageMain
  PageShell: typeof ConsoleUi.PageShell
  PageSidebar: typeof ConsoleUi.PageSidebar
  Panel: typeof ConsoleUi.Panel
  PanelBody: typeof ConsoleUi.PanelBody
  PanelHeader: typeof ConsoleUi.PanelHeader
  Popover: typeof ConsoleUi.Popover
  PopoverContent: typeof ConsoleUi.PopoverContent
  PopoverTrigger: typeof ConsoleUi.PopoverTrigger
  Pressable: typeof ConsoleUi.Pressable
  RawValueInput: typeof ConsoleUi.RawValueInput
  Select: typeof ConsoleUi.Select
  SegmentedControl: typeof ConsoleUi.SegmentedControl
  Separator: typeof ConsoleUi.Separator
  Selector: typeof ConsoleUi.Selector
  SettingsDeck: typeof ConsoleUi.SettingsDeck
  SettingsField: typeof ConsoleUi.SettingsField
  SettingsList: typeof ConsoleUi.SettingsList
  SettingsRow: typeof ConsoleUi.SettingsRow
  SettingsSection: typeof ConsoleUi.SettingsSection
  ShadcnAvatar: typeof ConsoleUi.ShadcnAvatar
  ShadcnAvatarFallback: typeof ConsoleUi.ShadcnAvatarFallback
  ShadcnAvatarGroup: typeof ConsoleUi.ShadcnAvatarGroup
  ShadcnAvatarGroupCount: typeof ConsoleUi.ShadcnAvatarGroupCount
  ShadcnAvatarImage: typeof ConsoleUi.ShadcnAvatarImage
  ShadcnButton: typeof ConsoleUi.ShadcnButton
  ShadcnCard: typeof ConsoleUi.ShadcnCard
  ShadcnCardAction: typeof ConsoleUi.ShadcnCardAction
  ShadcnCardContent: typeof ConsoleUi.ShadcnCardContent
  ShadcnCardDescription: typeof ConsoleUi.ShadcnCardDescription
  ShadcnCardFooter: typeof ConsoleUi.ShadcnCardFooter
  ShadcnCardHeader: typeof ConsoleUi.ShadcnCardHeader
  ShadcnCardTitle: typeof ConsoleUi.ShadcnCardTitle
  ShadcnCheckbox: typeof ConsoleUi.ShadcnCheckbox
  ShadcnDialog: typeof ConsoleUi.ShadcnDialog
  ShadcnDialogClose: typeof ConsoleUi.ShadcnDialogClose
  ShadcnDialogContent: typeof ConsoleUi.ShadcnDialogContent
  ShadcnDialogDescription: typeof ConsoleUi.ShadcnDialogDescription
  ShadcnDialogFooter: typeof ConsoleUi.ShadcnDialogFooter
  ShadcnDialogHeader: typeof ConsoleUi.ShadcnDialogHeader
  ShadcnDialogTitle: typeof ConsoleUi.ShadcnDialogTitle
  ShadcnDialogTrigger: typeof ConsoleUi.ShadcnDialogTrigger
  ShadcnDropdownMenuSub: typeof ConsoleUi.ShadcnDropdownMenuSub
  ShadcnDropdownMenuSubContent: typeof ConsoleUi.ShadcnDropdownMenuSubContent
  ShadcnDropdownMenuSubTrigger: typeof ConsoleUi.ShadcnDropdownMenuSubTrigger
  ShadcnKbd: typeof ConsoleUi.ShadcnKbd
  ShadcnKbdGroup: typeof ConsoleUi.ShadcnKbdGroup
  ShadcnProgress: typeof ConsoleUi.ShadcnProgress
  ShadcnSkeleton: typeof ConsoleUi.ShadcnSkeleton
  ShadcnSwitch: typeof ConsoleUi.ShadcnSwitch
  ShadcnTextarea: typeof ConsoleUi.ShadcnTextarea
  ShadcnTooltip: typeof ConsoleUi.ShadcnTooltip
  ShadcnTooltipContent: typeof ConsoleUi.ShadcnTooltipContent
  ShadcnTooltipTrigger: typeof ConsoleUi.ShadcnTooltipTrigger
  ShadcnBadge: typeof ConsoleUi.ShadcnBadge
  ShadcnDropdownMenu: typeof ConsoleUi.ShadcnDropdownMenu
  ShadcnDropdownMenuCheckboxItem: typeof ConsoleUi.ShadcnDropdownMenuCheckboxItem
  ShadcnDropdownMenuContent: typeof ConsoleUi.ShadcnDropdownMenuContent
  ShadcnDropdownMenuGroup: typeof ConsoleUi.ShadcnDropdownMenuGroup
  ShadcnDropdownMenuItem: typeof ConsoleUi.ShadcnDropdownMenuItem
  ShadcnDropdownMenuLabel: typeof ConsoleUi.ShadcnDropdownMenuLabel
  ShadcnDropdownMenuRadioGroup: typeof ConsoleUi.ShadcnDropdownMenuRadioGroup
  ShadcnDropdownMenuRadioItem: typeof ConsoleUi.ShadcnDropdownMenuRadioItem
  ShadcnDropdownMenuSeparator: typeof ConsoleUi.ShadcnDropdownMenuSeparator
  ShadcnDropdownMenuShortcut: typeof ConsoleUi.ShadcnDropdownMenuShortcut
  ShadcnDropdownMenuTrigger: typeof ConsoleUi.ShadcnDropdownMenuTrigger
  ShadcnInput: typeof ConsoleUi.ShadcnInput
  ShadcnSelect: typeof ConsoleUi.ShadcnSelect
  ShadcnSelectContent: typeof ConsoleUi.ShadcnSelectContent
  ShadcnSelectGroup: typeof ConsoleUi.ShadcnSelectGroup
  ShadcnSelectItem: typeof ConsoleUi.ShadcnSelectItem
  ShadcnSelectLabel: typeof ConsoleUi.ShadcnSelectLabel
  ShadcnSelectSeparator: typeof ConsoleUi.ShadcnSelectSeparator
  ShadcnSelectTrigger: typeof ConsoleUi.ShadcnSelectTrigger
  ShadcnSelectValue: typeof ConsoleUi.ShadcnSelectValue
  ShadcnTable: typeof ConsoleUi.ShadcnTable
  ShadcnTableBody: typeof ConsoleUi.ShadcnTableBody
  ShadcnTableCell: typeof ConsoleUi.ShadcnTableCell
  ShadcnTableHead: typeof ConsoleUi.ShadcnTableHead
  ShadcnTableHeader: typeof ConsoleUi.ShadcnTableHeader
  ShadcnTableRow: typeof ConsoleUi.ShadcnTableRow
  ShadcnTabs: typeof ConsoleUi.ShadcnTabs
  ShadcnTabsContent: typeof ConsoleUi.ShadcnTabsContent
  ShadcnTabsList: typeof ConsoleUi.ShadcnTabsList
  ShadcnTabsTrigger: typeof ConsoleUi.ShadcnTabsTrigger
  Skeleton: typeof ConsoleUi.Skeleton
  LiveBadge: typeof ConsoleUi.LiveBadge
  ProjectFolder: typeof ConsoleUi.ProjectFolder
  StatusDot: typeof ConsoleUi.StatusDot
  StatusPanel: typeof ConsoleUi.StatusPanel
  Switch: typeof ConsoleUi.Switch
  Table: typeof ConsoleUi.Table
  TableBody: typeof ConsoleUi.TableBody
  TableCaption: typeof ConsoleUi.TableCaption
  TableCell: typeof ConsoleUi.TableCell
  TableFooter: typeof ConsoleUi.TableFooter
  TableFrame: typeof ConsoleUi.TableFrame
  TableHead: typeof ConsoleUi.TableHead
  TableHeader: typeof ConsoleUi.TableHeader
  TableRow: typeof ConsoleUi.TableRow
  TableViewport: typeof ConsoleUi.TableViewport
  Tabs: typeof ConsoleUi.Tabs
  TabsContent: typeof ConsoleUi.TabsContent
  TabsList: typeof ConsoleUi.TabsList
  TabsTrigger: typeof ConsoleUi.TabsTrigger
  TerminalCommandLine: typeof ConsoleUi.TerminalCommandLine
  TerminalStream: typeof ConsoleUi.TerminalStream
  Toggle: typeof ConsoleUi.Toggle
  Tooltip: typeof ConsoleUi.Tooltip
  TooltipContent: typeof ConsoleUi.TooltipContent
  TooltipTrigger: typeof ConsoleUi.TooltipTrigger
  WorkerConfigurationDialog: typeof ConsoleUi.WorkerConfigurationDialog
  WorkerConfigurationPanel: typeof ConsoleUi.WorkerConfigurationPanel
  DirectoryPicker: typeof ConsoleUi.DirectoryPicker
  Wordmark: typeof ConsoleUi.Wordmark
} = {
  ActionLine,
  AnnotationLayer,
  AnnotationList,
  AnsiText,
  Badge,
  BottomSheet,
  BottomSheetClose,
  BottomSheetContent,
  BottomSheetDescription,
  BottomSheetTitle,
  BottomSheetTrigger,
  Breadcrumb,
  Button,
  Eyebrow,
  Kbd,
  KeyCombo,
  LiveRegion,
  MetaRow,
  SearchField,
  SecretKeyField,
  StatusBar,
  Toolbar,
  Card,
  CardBody,
  CardHighlight,
  CardHeader,
  Checkbox,
  Chip,
  CodeEditor,
  CodeHighlight,
  CollapsibleCard,
  CollapsibleCardContent,
  CollapsibleCardTrigger,
  ConfirmDialog,
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
  DialogTrigger,
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
  EmptyState,
  ErrorBoundary,
  FileDiff,
  IconButton,
  ImageThumbnailButton,
  ImageViewer,
  Input,
  JsonHighlight,
  List,
  ListGroup,
  ListGroupLabel,
  ListItem,
  Markdown,
  MarkdownPreview,
  ModelPicker,
  PageBody,
  PageHeader,
  PageMain,
  PageShell,
  PageSidebar,
  Panel,
  PanelBody,
  PanelHeader,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Pressable,
  RawValueInput,
  Select,
  SegmentedControl,
  Separator,
  Selector,
  SettingsDeck,
  SettingsField,
  SettingsList,
  SettingsRow,
  SettingsSection,
  ShadcnAvatar,
  ShadcnAvatarFallback,
  ShadcnAvatarGroup,
  ShadcnAvatarGroupCount,
  ShadcnAvatarImage,
  ShadcnButton,
  ShadcnCard,
  ShadcnCardAction,
  ShadcnCardContent,
  ShadcnCardDescription,
  ShadcnCardFooter,
  ShadcnCardHeader,
  ShadcnCardTitle,
  ShadcnCheckbox,
  ShadcnDialog,
  ShadcnDialogClose,
  ShadcnDialogContent,
  ShadcnDialogDescription,
  ShadcnDialogFooter,
  ShadcnDialogHeader,
  ShadcnDialogTitle,
  ShadcnDialogTrigger,
  ShadcnDropdownMenuSub,
  ShadcnDropdownMenuSubContent,
  ShadcnDropdownMenuSubTrigger,
  ShadcnKbd,
  ShadcnKbdGroup,
  ShadcnProgress,
  ShadcnSkeleton,
  ShadcnSwitch,
  ShadcnTextarea,
  ShadcnTooltip,
  ShadcnTooltipContent,
  ShadcnTooltipTrigger,
  ShadcnBadge,
  ShadcnDropdownMenu,
  ShadcnDropdownMenuCheckboxItem,
  ShadcnDropdownMenuContent,
  ShadcnDropdownMenuGroup,
  ShadcnDropdownMenuItem,
  ShadcnDropdownMenuLabel,
  ShadcnDropdownMenuRadioGroup,
  ShadcnDropdownMenuRadioItem,
  ShadcnDropdownMenuSeparator,
  ShadcnDropdownMenuShortcut,
  ShadcnDropdownMenuTrigger,
  ShadcnInput,
  ShadcnSelect,
  ShadcnSelectContent,
  ShadcnSelectGroup,
  ShadcnSelectItem,
  ShadcnSelectLabel,
  ShadcnSelectSeparator,
  ShadcnSelectTrigger,
  ShadcnSelectValue,
  ShadcnTable,
  ShadcnTableBody,
  ShadcnTableCell,
  ShadcnTableHead,
  ShadcnTableHeader,
  ShadcnTableRow,
  ShadcnTabs,
  ShadcnTabsContent,
  ShadcnTabsList,
  ShadcnTabsTrigger,
  Skeleton,
  LiveBadge,
  ProjectFolder,
  StatusDot,
  StatusPanel,
  Switch,
  Table,
  TableBody,
  TableCaption,
  TableCell,
  TableFooter,
  TableFrame,
  TableHead,
  TableHeader,
  TableRow,
  TableViewport,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  TerminalCommandLine,
  TerminalStream,
  Toggle,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  WorkerConfigurationDialog,
  WorkerConfigurationPanel,
  DirectoryPicker,
  Wordmark,
}

const workerBadgeProps: ConsoleUi.BadgeProps = { variant: 'ok' }
// Runtime hooks ride the api object next to `useTheme`, not the components record.
const workerUseConfirm: typeof ConsoleUi.useConfirm = useConfirm

/** Names the exact spot that is missing/extra when a promotion is incomplete. */
function expectSameNames(
  actual: readonly string[],
  expected: readonly string[],
  spot: string,
) {
  const missing = expected.filter((n) => !actual.includes(n))
  const extra = actual.filter((n) => !expected.includes(n))
  expect(
    { missing, extra },
    `${spot} — promoting a component touches: packages/console-ui/component-names.mjs, ` +
      'the `components` record in ade/web/src/lib/console-api.ts, packages/console-ui/index.d.ts, ' +
      'the `conformance` map in this test (type + value), then `node ade/web/scripts/generate-vendor-shims.mjs`',
  ).toEqual({ missing: [], extra: [] })
}

describe('@iii-dev/console-ui surface', () => {
  it('mirrors the decision chat request, handle and optional capabilities', () => {
    expectTypeOf<ConsoleUi.DecisionChatRequest>().toEqualTypeOf<DecisionChatRequest>()
    expectTypeOf<ConsoleUi.DecisionChatHandle>().toEqualTypeOf<DecisionChatHandle>()
    expectTypeOf<
      NonNullable<ConsoleUi.Host['chat']>['openDecisionChat']
    >().toEqualTypeOf<Host['chat']['openDecisionChat']>()
    expectTypeOf<
      NonNullable<ConsoleUi.Host['chat']>['rebindDecisionChat']
    >().toEqualTypeOf<Host['chat']['rebindDecisionChat']>()
  })

  it('has every name in the checked-in shim that pages import', () => {
    const shim = readFileSync(
      new URL('../../public/vendor/console-ui.js', import.meta.url),
      'utf8',
    )
    const missing = componentNames.filter(
      (name) => !shim.includes(`\n  ${name},\n`),
    )
    expect(missing).toEqual([])
  })
  it('the curated components record matches the package manifest', () => {
    expectSameNames(
      Object.keys(components),
      componentNames,
      'console-api.ts `components` vs component-names.mjs',
    )
  })

  it('every manifest component is type-conformance-checked above', () => {
    expectSameNames(
      Object.keys(conformance),
      componentNames,
      'conformance map vs component-names.mjs',
    )
  })

  it('the record and the named exports are the same objects', () => {
    for (const name of componentNames) {
      expect(components[name], name).toBe(
        conformance[name as keyof typeof conformance],
      )
    }
  })

  it('publishes the positive Badge treatment to worker UIs', () => {
    expect(workerBadgeProps.variant).toBe('ok')
    expect(components.Badge).toBe(Badge)
  })

  it('publishes useConfirm as a runtime hook', () => {
    expect(workerUseConfirm).toBe(useConfirm)
  })

  it('publishes only tokens that are on the page', async () => {
    // Tailwind says it itself, with not one class in use: a variable of the
    // inline theme is on the page only while the console happens to use it.
    const own = new URL('../../node_modules/tailwindcss/', import.meta.url)
    const { build } = await compile(
      readFileSync(new URL('../index.css', import.meta.url), 'utf8'),
      {
        base: '',
        loadStylesheet: async (id) => ({
          path: id,
          base: '',
          content:
            id === 'tailwindcss'
              ? readFileSync(new URL('index.css', own), 'utf8')
              : '',
        }),
      },
    )
    const page = build([])
    const missing = tokenNames.filter((token) => !page.includes(`${token}:`))
    expect(missing).toEqual([])
  })

  it('publishes stable class names backed by shared CSS recipes', () => {
    const recipesCss = readFileSync(
      new URL('../styles/ui-recipes.css', import.meta.url),
      'utf8',
    )
    expect(Object.values(uiClasses)).toEqual(uiClassNames)
    for (const className of uiClassNames) {
      expect(recipesCss, className).toContain(`.${className}`)
    }
  })

  it('lifts the tree action cluster out of flow where hover reveals it', () => {
    /* Hiding an action with `opacity` alone leaves it holding its width, so
       every action a row gains narrows every label in the tree. */
    const recipesCss = readFileSync(
      new URL('../styles/ui-recipes.css', import.meta.url),
      'utf8',
    )
    const hoverOnly = recipesCss.match(
      /@media \(hover: hover\) \{\n([\s\S]*?)\n\}\n/,
    )?.[1]

    expect(hoverOnly, 'hover-only tree rules').toContain(
      '.iii-ui-tree-item__actions',
    )
    expect(hoverOnly).toContain('position: absolute')
    expect(hoverOnly).toContain(':not([data-narrow])')
    /* ...and hands it back on hover, so the actions sit beside the label
       rather than on top of it. */
    expect(hoverOnly).toContain('position: static')
  })

  it('publishes the borderless card-highlight inset in both themes', () => {
    const themeCss = readFileSync(
      new URL('../index.css', import.meta.url),
      'utf8',
    )
    const recipesCss = readFileSync(
      new URL('../styles/ui-recipes.css', import.meta.url),
      'utf8',
    )
    const recipe = recipesCss.match(
      /\.iii-ui-card-highlight\s*\{([^}]*)\}/,
    )?.[1]

    // One alias onto the design-system palette; the dark theme flips the
    // palette, not the alias.
    expect(themeCss).toContain('--color-card-highlight: var(--muted);')
    expect(themeCss.match(/--color-card-highlight:/g)).toHaveLength(1)
    expect(recipe).toContain('border: 0;')
    expect(recipe).toContain('background: var(--color-card-highlight);')
  })

  it('publishes the navigation tree recipe with glyph tones in both themes', () => {
    const themeCss = readFileSync(
      new URL('../index.css', import.meta.url),
      'utf8',
    )
    const recipesCss = readFileSync(
      new URL('../styles/ui-recipes.css', import.meta.url),
      'utf8',
    )
    for (const tone of ['blue', 'purple', 'teal', 'green', 'amber', 'rose']) {
      expect(
        themeCss.match(new RegExp(`--color-glyph-${tone}:`, 'g')),
        tone,
      ).toHaveLength(2)
      expect(recipesCss).toContain(
        `.iii-ui-tree-item__icon[data-color="${tone}"]`,
      )
    }
    const row = recipesCss.match(/\.iii-ui-tree-item\s*\{([^}]*)\}/)?.[1]
    expect(row).toContain('var(--iii-ui-tree-depth, 0)')
    expect(row).toContain('font-size: 0.8125rem;')
    expect(row).toContain('font-weight: var(--font-weight-medium);')
    expect(recipesCss).toContain(
      '.iii-ui-tree-item__caret[aria-expanded="true"] > svg',
    )
  })

  it('disables pointer events only on the navigation tree caret placeholder', () => {
    const recipesCss = readFileSync(
      new URL('../styles/ui-recipes.css', import.meta.url),
      'utf8',
    )
    const caretPointerRules = [
      ...recipesCss.matchAll(
        /^([^\n{}]*\.iii-ui-tree-item__caret[^\n{}]*)\s*\{([^{}]*)\}/gm,
      ),
    ]
      .filter(([, , declarations]) =>
        declarations.includes('pointer-events: none'),
      )
      .map(([, selector]) => selector.trim())

    expect(caretPointerRules).toEqual([
      '.iii-ui-tree-item__caret[data-caret-placeholder]',
    ])
  })

  it('publishes the lift elevation as one composed token tinted per theme', () => {
    const themeCss = readFileSync(
      new URL('../index.css', import.meta.url),
      'utf8',
    )
    // One composed value, declared once…
    expect(themeCss.match(/--shadow-lift:/g)).toHaveLength(1)
    // …over ingredients each theme declares for itself.
    for (const ingredient of ['highlight', 'ring', 'edge', 'drop']) {
      expect(
        themeCss.match(new RegExp(`--iii-ui-lift-${ingredient}:`, 'g')),
        ingredient,
      ).toHaveLength(2)
    }
  })

  it('publishes the collapsible card transition with shared motion tokens', () => {
    const themeCss = readFileSync(
      new URL('../index.css', import.meta.url),
      'utf8',
    )
    const recipesCss = readFileSync(
      new URL('../styles/ui-recipes.css', import.meta.url),
      'utf8',
    )
    const contentRecipe = recipesCss.match(
      /\.iii-ui-collapsible-card__content\s*\{([^}]*)\}/,
    )?.[1]
    const triggerRecipe = recipesCss.match(
      /\.iii-ui-collapsible-card__trigger\s*\{([^}]*)\}/,
    )?.[1]
    const innerRecipe = recipesCss.match(
      /\.iii-ui-collapsible-card__content-inner\s*\{([^}]*)\}/,
    )?.[1]

    expect(contentRecipe).toContain('grid-template-rows: 0fr;')
    // The caller owns header density (`p-*`). Declaring padding in this
    // unlayered public recipe would override Tailwind utilities in workers.
    expect(triggerRecipe).not.toMatch(/(?:^|\s)padding(?:-[^:]+)?:/)
    expect(contentRecipe).toContain('var(--motion-duration-panel)')
    expect(contentRecipe).toContain('var(--motion-ease-exit)')
    expect(innerRecipe).toContain(
      'transition: transform var(--motion-duration-panel)',
    )
    expect(recipesCss).toContain(
      '.iii-ui-collapsible-card__content[data-state="open"]',
    )
    expect(recipesCss).toContain('grid-template-rows: 1fr;')
    expect(recipesCss).toContain('var(--motion-ease-enter)')
    expect(themeCss).toMatch(
      /@media \(prefers-reduced-motion: reduce\)[\s\S]*?--motion-duration-panel: 0ms;/,
    )
  })

  it('keeps selection recipes neutral instead of accent-colored', () => {
    const recipesCss = readFileSync(
      new URL('../styles/ui-recipes.css', import.meta.url),
      'utf8',
    )
    const selectedBlocks = [
      ...recipesCss.matchAll(
        /[^{}]*(?:data-selected|aria-selected|aria-current|aria-checked)[^{}]*\{([^{}]*)\}/g,
      ),
    ]
    expect(selectedBlocks.length).toBeGreaterThan(0)
    for (const block of selectedBlocks) {
      expect(block[1]).not.toContain('--color-accent')
    }
  })
})
