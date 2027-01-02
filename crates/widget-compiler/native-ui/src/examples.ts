/**
 * For tsc alone: what the examples and the tests' widgets find in
 * '@iii-dev/native-ui' beside what the package has. build.mjs gives them
 * index.ts under that name.
 */
import type {} from '@iii-dev/native-ui'
import type * as kept from './kept'
import type * as pushed from './pushed'

declare module '@iii-dev/native-ui' {
  export const useData: typeof pushed.useData
  export const useKept: typeof kept.useKept
}
