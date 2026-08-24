// @vitest-environment jsdom
//
// Digital Voice has its own Settings tab so FT8 can stay on the QMX (Radio ▸ Audio)
// while DMR/YSF/D-Star/EchoLink use a headset. These tests pin that split: the Voice
// tab owns the headset pickers, the Digital tab does not, and changing one does not
// rewrite the other.
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { render, screen, cleanup, fireEvent } from '@testing-library/react'
import { SettingsPanel } from './SettingsPanel'
import type { FeaturesApi } from '../useFeatures'
import defaultSettings from './__fixtures__/defaultSettings.json'

const api = vi.hoisted(() => {
  const spies: Record<string, ReturnType<typeof vi.fn>> = {}
  const get = (name: string) => {
    if (!spies[name]) spies[name] = vi.fn(() => Promise.resolve(null))
    return spies[name]
  }
  return { spies, get }
})

vi.mock('../api', async (importOriginal) => {
  const actual = await importOriginal<Record<string, unknown>>()
  const mod: Record<string, unknown> = {}
  for (const name of Object.keys(actual)) {
    mod[name] = typeof actual[name] === 'function' ? api.get(name) : actual[name]
  }
  return mod
})
vi.mock('../toast', () => ({
  pushToast: vi.fn(),
  withErrorToast: vi.fn(async (fn: () => Promise<unknown>) => fn()),
}))

const features: FeaturesApi = {
  enabled: () => true,
  setEnabled: vi.fn(),
  all: () => [],
  profile: 'full',
  setProfile: vi.fn(),
} as unknown as FeaturesApi

const DEVICES = {
  input: [
    { name: 'QMX CODEC', label: 'QMX CODEC' },
    { name: 'Headset Mic', label: 'Headset Mic' },
  ],
  output: [
    { name: 'QMX CODEC out', label: 'QMX CODEC out' },
    { name: 'Headset Speakers', label: 'Headset Speakers' },
  ],
}

function renderPanel() {
  return render(
    <SettingsPanel
      activeRadioId={0}
      scale={1 as never}
      scaleMode={'auto' as never}
      scaleCap={1 as never}
      onScaleModeChange={() => {}}
      onScaleCapChange={() => {}}
      density={'comfortable' as never}
      onDensityChange={() => {}}
      onResetLayout={() => {}}
      features={features}
    />,
  )
}

beforeEach(() => {
  for (const spy of Object.values(api.spies)) {
    spy.mockClear()
    spy.mockImplementation(() => Promise.resolve(null))
  }
  api.get('getRigModels').mockImplementation(() => Promise.resolve([]))
  api.get('getAllRigModels').mockImplementation(() => Promise.resolve([]))
  api.get('getSerialPortsDetailed').mockImplementation(() => Promise.resolve([]))
  api.get('getBandPlan').mockImplementation(() => Promise.resolve([]))
  api.get('getAudioDevices').mockImplementation(() => Promise.resolve(DEVICES))
  api.get('getCredentialsStatus').mockImplementation(() => Promise.resolve([]))
  api.get('getConnectionLog').mockImplementation(() => Promise.resolve([]))
  api.get('detectRigs').mockImplementation(() => Promise.resolve([]))
  api.get('appVersion').mockImplementation(() => Promise.resolve('2.0.0'))
  api.get('getSettings').mockImplementation(() =>
    Promise.resolve({
      ...defaultSettings,
      mycall: 'W9FST',
      mygrid: 'DM43',
      audioIn: 'QMX CODEC',
      audioOut: 'QMX CODEC out',
      dvAudioIn: '',
      dvAudioOut: '',
    } as never),
  )
})
afterEach(cleanup)

const openTab = async (name: string) =>
  fireEvent.click(await screen.findByRole('tab', { name }))

const picker = async (name: string) => {
  const caption = await screen.findByText(name, { selector: '.settings-label' })
  const sel = caption.closest('label')?.querySelector('select')
  if (!sel) throw new Error(`no <select> under the "${name}" field`)
  return sel as HTMLSelectElement
}

describe('Voice is its own Settings tab', () => {
  it('has a Voice tab on the rail', async () => {
    renderPanel()
    expect(await screen.findByRole('tab', { name: 'Voice' })).toBeTruthy()
  })

  it('Digital Voice and Headset audio live on Voice, not Digital', async () => {
    renderPanel()
    await openTab('Digital')
    expect(screen.queryByText('Digital Voice', { selector: 'legend' })).toBeNull()
    expect(screen.queryByText('Headset audio', { selector: 'legend' })).toBeNull()
    await openTab('Voice')
    expect(await screen.findByText('Digital Voice', { selector: 'legend' })).toBeTruthy()
    expect(await screen.findByText('Headset audio', { selector: 'legend' })).toBeTruthy()
  })
})

describe('headset I/O is independent of Radio ▸ Audio', () => {
  it('picks a headset without rewriting the QMX devices', async () => {
    renderPanel()
    await openTab('Voice')
    const mic = await picker('Headset mic')
    const spk = await picker('Headset speakers')
    fireEvent.change(mic, { target: { value: 'Headset Mic' } })
    fireEvent.change(spk, { target: { value: 'Headset Speakers' } })
    expect(mic.value).toBe('Headset Mic')
    expect(spk.value).toBe('Headset Speakers')

    await openTab('Radio')
    const rx = await picker('Input Device (RX)')
    const tx = await picker('Output Device (TX)')
    expect(rx.value).toBe('QMX CODEC')
    expect(tx.value).toBe('QMX CODEC out')
  })
})
