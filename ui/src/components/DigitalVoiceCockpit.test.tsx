// @vitest-environment jsdom
import { describe, it, expect, vi, afterEach } from 'vitest'
import { render, screen, cleanup } from '@testing-library/react'
import { DigitalVoiceCockpit } from './DigitalVoiceCockpit'
import type { AppSnapshot, Settings } from '../types'

vi.mock('../api', () => ({
  dvCatalog: vi.fn(() =>
    Promise.resolve([{ id: '91', name: 'World Wide', network: 'BrandMeister', kind: 'dmr' }]),
  ),
  dvConnect: vi.fn(() => Promise.resolve({})),
  dvDisconnect: vi.fn(() => Promise.resolve({})),
  dvPtt: vi.fn(() => Promise.resolve({})),
  haltTx: vi.fn(() => Promise.resolve({})),
}))

afterEach(cleanup)

const snap = {
  mycall: 'W9FST',
  mygrid: 'DM43',
  dv: { kind: 'dmr', link: 'idle', ptt: false, note: '', heard: [] },
} as unknown as AppSnapshot

const settings = {
  dvDmrId: 1234567,
  dvDmrNetwork: 'brandmeister',
  dvAudioIn: 'Headset Mic',
  dvAudioOut: 'Headset Speakers',
} as Settings

describe('DigitalVoiceCockpit', () => {
  it('names the network and keeps Stop TX on the dock', () => {
    render(
      <DigitalVoiceCockpit
        kind="dmr"
        snap={snap}
        settings={settings}
        onSnap={() => {}}
        active
      />,
    )
    expect(screen.getByRole('heading', { name: 'DMR' })).toBeTruthy()
    expect(screen.getByRole('button', { name: 'Stop TX' })).toBeTruthy()
    expect(screen.getByRole('button', { name: 'PTT' })).toBeTruthy()
    expect(screen.getByText(/Headset mic · Headset Mic/)).toBeTruthy()
    expect(screen.getByText(/Headset speakers · Headset Speakers/)).toBeTruthy()
  })
})
