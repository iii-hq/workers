import type { BuildOptions } from '@iii-dev/native-ui/build'

export const SHIPS: Pick<
  BuildOptions,
  'ns' | 'failBytes' | 'dropTestTags' | 'shortChildren' | 'dropUnusedTypes' | 'shareStrings' | 'dropFiles'
>
