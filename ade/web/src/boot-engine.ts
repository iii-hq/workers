/**
 * Imported first by `main.tsx`, so it runs before any other module: the
 * page's storage is scoped to the engine this tab boots on before anything
 * reads it (see `lib/engine-storage`).
 */
import { installEngineStorage } from '@/lib/engine-storage'

installEngineStorage()
