import type { Meta, StoryObj } from '@storybook/react-vite'
import { BrandMark } from './BrandMark'

const meta = {
  title: 'Workspace/BrandMark',
  component: BrandMark,
  args: { versions: { devPage: false, ade: '1.18.4', engine: '0.28.2' } },
} satisfies Meta<typeof BrandMark>

export default meta
type Story = StoryObj<typeof meta>

export const Stable: Story = {}
export const Dev: Story = {
  args: { versions: { devPage: false, ade: '1.18.4+dev', engine: '0.28.2' } },
}
export const Alpha: Story = {
  args: {
    versions: { devPage: false, ade: '1.18.4', engine: '0.28.1-alpha.4' },
  },
}
export const ReleaseCandidate: Story = {
  args: { versions: { devPage: false, ade: '1.18.4', engine: '0.28.2-rc.1' } },
}
