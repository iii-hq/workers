/**
 * `@iii-dev/native-ui-web/host`: the host model without React (the
 * protocol, the tree, the VM transport), for a host of your own or a test.
 */

export {
  BINDING_KEY,
  type Catalog,
  catalog,
  checkValue,
  type EventSpec,
  eventNames,
  eventsByName,
  eventsByTag,
  eventTag,
  ICON_NAMES,
  isBinding,
  type Json,
  type JsonObject,
  type PropSpec,
  propByName,
  propOf,
  type RequestSpec,
  readableValue,
  type SlotSpec,
  slotName,
  slotSpec,
  type TypeSpec,
  typesByName,
  typesByTag,
  typeTag,
  wireValue,
} from './catalog'
export { FileError, type FileUse, type HostFile, isFile, type ReadFile } from './files'
export {
  type CallHandler,
  type Card,
  type Dialog,
  defaultEnv,
  type Env,
  HOST_CATALOG,
  HOST_VERSION,
  HostError,
  type HostState,
  type LogEntry,
  type MenuAction,
  type MountedWidget,
  type ObserverHandler,
  type ReadyInfo,
  type Toast,
  WebHost,
  type WebHostOptions,
  WIDGET_BOX,
  type WidgetDeclaration,
  type WidgetMount,
  type WidgetSize,
  type WireEntry,
} from './host'
export { type HostNode, HostTree, itemPath, type JsonObjectItem, type NodeView } from './tree'
export {
  createWorkerVm,
  type VmFactory,
  type VmMessage,
  type VmOptions,
  type VmTransport,
  WORKER_BOOTSTRAP,
} from './vm'
