import type { Meta, StoryObj } from '@storybook/react-vite'
import type { ProviderListEntry } from '@/lib/models-catalog'
import type { ProviderAccount } from '@/lib/provider-accounts'
import anthropicIcon from '../../../../../provider-anthropic/assets/icon.svg?raw'
import antigravityIcon from '../../../../../provider-antigravity/assets/icon.svg?raw'
import claudeCodeIcon from '../../../../../provider-claude-code/assets/icon.svg?raw'
import copilotIcon from '../../../../../provider-github-copilot/assets/icon.svg?raw'
import llamacppIcon from '../../../../../provider-llamacpp/assets/icon.svg?raw'
import openaiIcon from '../../../../../provider-openai/assets/icon.svg?raw'
import codexIcon from '../../../../../provider-openai-codex/assets/icon.svg?raw'
import openrouterIcon from '../../../../../provider-openrouter/assets/icon.svg?raw'
import { ModelDetails, type ModelDetailsProps } from './ModelDetailsPopover'

/* Demo people and keys only, never real ones. */

/* The marks the provider workers ship (each `assets/icon.svg`). */
const ICONS: Record<string, string> = {
  antigravity: antigravityIcon,
  anthropic: anthropicIcon,
  'claude-code': claudeCodeIcon,
  'github-copilot': copilotIcon,
  llamacpp: llamacppIcon,
  'openai-codex': codexIcon,
  openai: openaiIcon,
  openrouter: openrouterIcon,
}

function provider(
  id: string,
  display_name: string,
  extra: Partial<ProviderListEntry> = {},
): ProviderListEntry {
  return {
    id,
    display_name,
    supports_model_listing: true,
    available: true,
    icon_svg: ICONS[id],
    ...extra,
  }
}

interface Sample extends ModelDetailsProps {
  caption: string
}

const subscription = (account: ProviderAccount) => account

const SAMPLES: Sample[] = [
  {
    caption: 'Claude Code, signed in with a Team plan',
    modelId: 'claude-code::claude-fable-5-2',
    modelLabel: 'Fable 5.2',
    providerId: 'claude-code',
    providerLabel: 'Claude Code',
    provider: provider('claude-code', 'Claude Code'),
    account: subscription({
      label: 'sam@acme.dev',
      personal: 'email',
      title: 'Claude Code account',
      multiple: false,
      email: 'sam@acme.dev',
      organization: 'Acme',
      method: 'Claude Team account',
    }),
  },
  {
    caption: 'Claude Code, one of several accounts',
    modelId: 'claude-code::claude-opus-5-5',
    modelLabel: 'Opus 5.5',
    providerId: 'claude-code',
    providerLabel: 'Claude Code',
    provider: provider('claude-code', 'Claude Code'),
    account: subscription({
      id: 'work',
      label: 'Work',
      title: 'Claude Code account Work',
      color: 'blue',
      multiple: true,
      email: 'sam@acme.dev',
      method: 'Claude Max 20x account',
    }),
  },
  {
    caption: 'Codex, ChatGPT sign-in',
    modelId: 'openai-codex::gpt-5.5-codex',
    modelLabel: 'GPT-5.5 Codex',
    providerId: 'openai-codex',
    providerLabel: 'Codex',
    provider: provider('openai-codex', 'Codex'),
    account: subscription({
      label: 'sam@acme.dev',
      personal: 'email',
      title: 'ChatGPT account',
      multiple: false,
      email: 'sam@acme.dev',
      detail: '4f2b9c1e-7a10-4d3e-9b8c-2e6f0a1d5c77',
      method: 'ChatGPT Plus account',
    }),
  },
  {
    caption: 'GitHub Copilot, GitHub sign-in',
    modelId: 'github-copilot::gpt-5.5',
    modelLabel: 'GPT-5.5',
    providerId: 'github-copilot',
    providerLabel: 'GitHub Copilot',
    provider: provider('github-copilot', 'GitHub Copilot'),
    account: subscription({
      label: 'samacme',
      personal: 'username',
      title: 'GitHub account',
      multiple: false,
      username: 'samacme',
      email: 'sam@acme.dev',
      method: 'Copilot Individual account',
    }),
  },
  {
    caption: 'Antigravity, Google sign-in',
    modelId: 'antigravity::gemini-3-pro',
    modelLabel: 'Gemini 3 Pro',
    providerId: 'antigravity',
    providerLabel: 'Antigravity',
    provider: provider('antigravity', 'Antigravity'),
    account: subscription({
      label: 'Google account',
      title: 'Antigravity, Google account',
      multiple: false,
      method: 'Google account',
    }),
  },
  {
    caption: 'Anthropic, API key in Secrets',
    modelId: 'anthropic::claude-sonnet-5-5',
    modelLabel: 'Sonnet 5.5',
    providerId: 'anthropic',
    providerLabel: 'Anthropic',
    provider: provider('anthropic', 'Anthropic', {
      credential_env_var: 'ANTHROPIC_API_KEY',
      credential_source: 'secret',
      configured: true,
    }),
    account: {
      label: 'sk-ant-…a1b2',
      title: 'API key sk-ant-…a1b2',
      multiple: false,
      method: 'API key',
    },
  },
  {
    caption: 'OpenAI, API key from the environment',
    modelId: 'openai::gpt-5.5',
    modelLabel: 'GPT-5.5',
    providerId: 'openai',
    providerLabel: 'OpenAI',
    provider: provider('openai', 'OpenAI', {
      credential_env_var: 'OPENAI_API_KEY',
      credential_source: 'env',
      configured: true,
    }),
    account: null,
  },
  {
    caption: 'OpenRouter, no key yet',
    modelId: 'openrouter::deepseek/deepseek-v4',
    modelLabel: 'DeepSeek V4',
    providerId: 'openrouter',
    providerLabel: 'OpenRouter',
    provider: provider('openrouter', 'OpenRouter', {
      credential_env_var: 'OPENROUTER_API_KEY',
      configured: false,
    }),
    account: null,
  },
  {
    caption: 'llama.cpp, on this machine',
    modelId: 'llamacpp::qwen3-32b',
    modelLabel: 'Qwen3 32B',
    providerId: 'llamacpp',
    providerLabel: 'llama.cpp',
    provider: provider('llamacpp', 'llama.cpp'),
    account: null,
  },
  {
    caption: 'Codex while its worker restarts',
    modelId: 'openai-codex::gpt-5.5-codex',
    modelLabel: 'GPT-5.5 Codex',
    providerId: 'openai-codex',
    providerLabel: 'Codex',
    unavailable: true,
    provider: provider('openai-codex', 'Codex', { available: false }),
    account: subscription({
      label: 'sam@acme.dev',
      personal: 'email',
      title: 'ChatGPT account',
      multiple: false,
      email: 'sam@acme.dev',
      method: 'ChatGPT Plus account',
    }),
  },
]

function Gallery() {
  return (
    <div className="grid grid-cols-[repeat(auto-fill,22rem)] items-start gap-x-6 gap-y-8 bg-canvas p-8">
      {SAMPLES.map(({ caption, ...details }) => (
        <figure key={caption} className="flex flex-col gap-2">
          <figcaption className="text-xs text-ink-faint">{caption}</figcaption>
          <div
            data-sample
            className="flex w-[22rem] flex-col gap-2.5 rounded-lg bg-popover p-2.5 font-inter text-sm text-popover-foreground shadow-floating ring-1 ring-popover-edge"
          >
            <ModelDetails {...details} />
          </div>
        </figure>
      ))}
    </div>
  )
}

/* The connection details a model's account button opens, one per kind of
   provider: subscription sign-ins, API keys, local, and a restart. */
const meta = {
  title: 'Chat/ModelDetails',
  component: Gallery,
  parameters: { layout: 'fullscreen' },
} satisfies Meta<typeof Gallery>

export default meta
type Story = StoryObj<typeof meta>

export const EveryProvider: Story = {}
