/**
 * @iii-dev/native-ui-web/parts: some of the host's renderers as plain React components, with typed props and no
 * host, catalogue or icons table. Import `@iii-dev/native-ui-web/parts.css` once, draw under a `.nui-root` and give
 * it the --nui-* variables.
 */

export type { ToneName } from './render/colors'
export type { Step, StepState } from './render/data-pure'
export {
  Avatar,
  type AvatarProps,
  Gauge,
  type GaugeProps,
  hueOfName,
  initialsOf,
  Meter,
  type MeterProps,
  type MeterSegment,
  StepMarker,
  Steps,
  type StepsProps,
  StepTile,
  type StepTileProps,
  Timestamp,
  type TimestampProps,
} from './render/parts'
export { Chart, type ChartProps, type ChartThreshold, type ChartTones, type PartProps } from './render/parts-chart'
export type { TimeStyle } from './render/timefmt'
