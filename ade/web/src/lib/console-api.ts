/**
 * The `@iii-dev/console-ui` surface — what injected scripts reach through
 * the import map's `/vendor/console-ui.js` shim (which re-exports from
 * `window.__III_CONSOLE__.api`; the shim also re-exports every curated
 * component by name, from the manifest in packages/console-ui).
 *
 * `main.tsx` assigns the boot global before anything else runs, then fills
 * `api` in once the shared engine client resolves and starts the loader —
 * injected modules are only ever imported by the loader, so they never
 * observe a null `api`.
 */

import tokenNames from '@iii-dev/console-ui/token-names'
import sharedUiClasses from '@iii-dev/console-ui/ui-classes'
import { lazy } from 'react'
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
import { useTheme } from '@/hooks/use-theme'
import type { IiiClient } from '@/lib/iii-client'
import { Markdown } from '@/lib/markdown'
import { CodeHighlight, JsonHighlight } from '@/lib/syntax'
import { WorkerConfigurationDialog } from '@/pages/Workers/components/WorkerConfigurationDialog'
import { WorkerConfigurationPanel } from '@/pages/Workers/components/WorkerConfigurationPanel'
import type { ConsoleApi, ExtensionIii } from '@/types/injectable-ui'

/* It carries the terminal engine, so it comes with the first terminal that is
   shown; a static import would put the engine into every first visit. */
const SharedTerminal = lazy(() =>
  import('@/components/ui/terminal').then((module) => ({
    default: module.SharedTerminal,
  })),
)

/**
 * The curated library. Radix-composed components ship with their parts —
 * a `Dialog` without `DialogContent` would be unusable. Exported for the
 * conformance test, which pins this record to the package's
 * component-names manifest (the shim's export list).
 */
export const components: ConsoleApi['components'] = {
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
  StatusBar,
  Toolbar,
  Card,
  CardBody,
  CardHighlight,
  CardHeader,
  Checkbox,
  Chip,
  ConfirmDialog,
  Dialog,
  CollapsibleCard,
  CollapsibleCardContent,
  CollapsibleCardTrigger,
  DialogTrigger,
  DialogClose,
  DialogContent,
  DialogTitle,
  DialogDescription,
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuCheckboxItem,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubTrigger,
  DropdownMenuSubContent,
  EmptyState,
  ErrorBoundary,
  FileDiff,
  IconButton,
  ImageThumbnailButton,
  ImageViewer,
  Input,
  List,
  ListGroup,
  ListGroupLabel,
  ListItem,
  PageShell,
  PageHeader,
  PageBody,
  PageSidebar,
  PageMain,
  Panel,
  PanelBody,
  PanelHeader,
  Popover,
  PopoverContent,
  PopoverTrigger,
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
  // Same component under its older Shadcn* name, for worker bundles
  // published before the console's Tooltip became the shadcn one.
  ShadcnTooltip: Tooltip,
  ShadcnTooltipContent: TooltipContent,
  ShadcnTooltipTrigger: TooltipTrigger,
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
  TabsList,
  TabsTrigger,
  TabsContent,
  SharedTerminal,
  TerminalCommandLine,
  TerminalStream,
  Toggle,
  Tooltip,
  TooltipTrigger,
  TooltipContent,
  CodeEditor,
  CodeHighlight,
  JsonHighlight,
  Markdown,
  MarkdownPreview,
  ModelPicker,
  SecretKeyField,
  // Compatibility bridge for older worker bundles. New pages set
  // `configurationId`; the Console supplies the PageHeader action and opens
  // the worker inside global Settings.
  WorkerConfigurationDialog,
  WorkerConfigurationPanel,
  DirectoryPicker,
  Wordmark,
}

/** Public token/recipe inventories are canonicalized in the workspace package. */
export const tokens: readonly string[] = tokenNames
export const uiClasses = sharedUiClasses

/** Reactive theme, without the setter — extensions follow, never drive. */
function useThemeValue(): 'light' | 'dark' {
  const [theme] = useTheme()
  return theme
}

/**
 * Narrow the shared client to the extension surface. TS types erase and
 * `Object.freeze` is shallow, so this is a wrapper object that simply does
 * not carry `dispose` — not the raw `IiiClient`.
 */
export function buildConsoleApi(client: IiiClient): ConsoleApi {
  const iii: ExtensionIii = {
    browserId: client.browserId,
    call: (functionId, payload, options) =>
      client.call(functionId, payload, options),
    trigger: (functionId, payload, options) =>
      client.call(functionId, payload, options),
    on: (functionId, handler) => client.on(functionId, handler),
    observe: (source, target, options) =>
      client.observe(source, target, options),
    addConnectionStateListener: (handler) =>
      client.addConnectionStateListener(handler),
  }
  return Object.freeze({
    iii: Object.freeze(iii),
    components: Object.freeze({ ...components }),
    useTheme: useThemeValue,
    useConfirm,
    tokens: Object.freeze([...tokens]),
    uiClasses,
  })
}
