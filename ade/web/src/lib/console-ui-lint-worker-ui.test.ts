import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { lintWorkerUi } from '@iii-dev/console-ui/lint-worker-ui'
import { afterEach, expect, it } from 'vitest'

let root = ''
afterEach(() => rmSync(root, { recursive: true, force: true }))

it('names an import of zod that bundles every language', () => {
  root = mkdtempSync(join(tmpdir(), 'lint-worker-ui-'))
  writeFileSync(
    join(root, 'page.tsx'),
    [
      "import * as z from 'zod'",
      "import type { z as Types } from 'zod'",
      "import * as mini from 'zod/mini'",
      "import { type z, string } from 'zod'",
      "import { string as z } from 'zod'",
      "import { object, type z as Types } from 'zod/mini'",
      "import type zod from 'zod'",
      "import { z } from 'zod'",
      "import { z } from 'zod/mini'",
      "import z from 'zod'",
      "import zod, { string } from 'zod'",
      "import zod, * as schemas from 'zod'",
      "import { default as schemas } from 'zod/mini'",
      "import { string, z as schemas } from 'zod'",
      "import {\n  object,\n  z,\n} from 'zod'",
    ].join('\n'),
  )
  const { errors, warnings } = lintWorkerUi({ root, scope: 'demo' })
  expect(errors).toEqual([])
  expect(warnings.map(({ rule, line }) => [rule, line])).toEqual([
    ['zod-import', 8],
    ['zod-import', 9],
    ['zod-import', 10],
    ['zod-import', 11],
    ['zod-import', 12],
    ['zod-import', 13],
    ['zod-import', 14],
    ['zod-import', 15],
  ])
})
