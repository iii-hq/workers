import type { Provider, ProviderId } from '@/playground/types'

export interface Door {
  id: Exclude<ProviderId, 'script'>
  title: string
  host: string
  /** How its keys begin. */
  looks: string
  /** Where one is made. */
  keys: string
  /** What is worth knowing before a key is used here. */
  tip: string
  open(key: string): Promise<Provider>
}

export const DOORS: Door[] = [
  {
    id: 'anthropic',
    title: 'Anthropic',
    host: 'api.anthropic.com',
    looks: 'sk-ant-…',
    keys: 'https://platform.claude.com/settings/keys',
    tip: 'Make one for this alone, in a workspace of its own, with a short life. An organization with zero data retention can’t be called from a browser.',
    open: async (key) => (await import('@/playground/providers/anthropic')).anthropic(key),
  },
  {
    id: 'openai',
    title: 'OpenAI',
    host: 'api.openai.com',
    looks: 'sk-proj-…',
    keys: 'https://platform.openai.com/api-keys',
    tip: 'Make one for this alone, in a project with a small budget, and delete it when you are done.',
    open: async (key) => (await import('@/playground/providers/openai')).openai(key),
  },
  {
    id: 'deepseek',
    title: 'DeepSeek',
    host: 'api.deepseek.com',
    looks: 'sk-…',
    keys: 'https://platform.deepseek.com/api_keys',
    tip: 'Make one for this alone, and delete it when you are done.',
    open: async (key) => (await import('@/playground/providers/deepseek')).deepseek(key),
  },
]
