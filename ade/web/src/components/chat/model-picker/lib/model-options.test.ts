import { describe, expect, it } from 'vitest'

import {
  buildExplicitProviderOptionSelectionsFromDescriptors,
  getProviderOptionDescriptors,
} from './model-options'
import type { ModelCapabilities } from './types'

const codexCaps: ModelCapabilities = {
  optionDescriptors: [
    {
      id: 'reasoningEffort',
      label: 'Reasoning',
      type: 'select',
      options: [
        { id: 'xhigh', label: 'Extra High' },
        { id: 'high', label: 'High', isDefault: true },
      ],
      currentValue: 'high',
    },
    {
      id: 'fastMode',
      label: 'Fast Mode',
      type: 'boolean',
    },
  ],
}

describe('descriptor helpers', () => {
  it('builds dispatch options only from explicit selections', () => {
    const descriptors = getProviderOptionDescriptors({
      caps: codexCaps,
      selections: [{ id: 'fastMode', value: true }],
    })

    expect(
      buildExplicitProviderOptionSelectionsFromDescriptors(
        descriptors,
        undefined,
      ),
    ).toBe(undefined)
    expect(
      buildExplicitProviderOptionSelectionsFromDescriptors(descriptors, [
        { id: 'fastMode', value: true },
      ]),
    ).toEqual([{ id: 'fastMode', value: true }])
  })

  it('dispatches an old Ultracode effort as Extra High with the Ultracode toggle', () => {
    const legacy = [{ id: 'effort', value: 'ultracode' }]
    const descriptors = getProviderOptionDescriptors({
      caps: {
        optionDescriptors: [
          {
            id: 'effort',
            label: 'Reasoning',
            type: 'select',
            options: [
              { id: 'high', label: 'High', isDefault: true },
              { id: 'xhigh', label: 'Extra High' },
            ],
          },
          { id: 'ultracode', label: 'Ultracode', type: 'boolean' },
        ],
      },
      selections: legacy,
    })

    expect(
      buildExplicitProviderOptionSelectionsFromDescriptors(descriptors, legacy),
    ).toEqual([
      { id: 'effort', value: 'xhigh' },
      { id: 'ultracode', value: true },
    ])
  })
})
