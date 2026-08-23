// @vitest-environment jsdom
//
// The Stations rail (right column) must show the same US state / CA province
// the Band Activity row and the Call Roster State column already do. The DTO
// has carried `state` since that work; the card never printed it.
import { describe, it, expect, afterEach } from 'vitest'
import { render, screen, cleanup } from '@testing-library/react'
import { StationList } from './StationList'
import type { NeedTag, Station } from '../types'

afterEach(cleanup)

const station = (call: string, extra: Partial<Station> = {}): Station =>
  ({
    call,
    grid: 'FN31',
    snr: -5,
    lastHeardSlot: 10,
    heardCount: 1,
    presence: 'active',
    worked: false,
    ...extra,
  }) as Station

function mount(stations: Station[]) {
  return render(
    <StationList
      stations={stations}
      myGrid="DM43"
      currentSlot={10}
      activePeer={null}
      unreadByPeer={{}}
      needByCall={new Map<string, NeedTag>()}
      onSelect={() => {}}
      onCall={() => {}}
      conversations={[]}
      onArchive={() => {}}
      bandActive={false}
      bandUnread={0}
      onSelectBand={() => {}}
    />,
  )
}

function card(call: string): HTMLElement {
  return screen.getByTitle(`Double-click to work ${call}`)
}

describe('Stations shows the state next to the callsign', () => {
  it('prints the US state as a pill immediately after the call', () => {
    mount([
      station('W1AW', { country: 'United States', state: 'CT', grid: 'FN31' }),
    ])
    const row = card('W1AW')
    const pill = row.querySelector('.station-state')
    expect(pill?.textContent).toBe('CT')
    const call = row.querySelector('.station-call')!
    expect(call.compareDocumentPosition(pill!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  })

  it('repeats the state on the location line after the country', () => {
    mount([
      station('W1AW', { country: 'United States', state: 'CT', grid: 'FN31' }),
    ])
    const line2 = card('W1AW').querySelector('.station-line2')!.textContent ?? ''
    expect(line2).toMatch(/United States/)
    expect(line2).toMatch(/CT/)
    expect(line2).toMatch(/FN31/)
    expect(line2.indexOf('United States')).toBeLessThan(line2.indexOf('CT'))
    expect(line2.indexOf('CT')).toBeLessThan(line2.indexOf('FN31'))
  })

  it('does not invent a state for DX', () => {
    mount([station('DL1ABC', { country: 'Germany', grid: 'JO31' })])
    const row = card('DL1ABC')
    expect(row.querySelector('.station-state')).toBeNull()
    expect(row.querySelector('.station-state-inline')).toBeNull()
    expect(row.querySelector('.station-line2')!.textContent).toMatch(/Germany/)
  })
})

describe('Stations shows CQ status next to the call', () => {
  const calling = (call: string) => card(call).querySelector('.station-calling')

  it('prints CQ when the station is calling nobody', () => {
    mount([station('FREE', { calling: null })])
    const el = calling('FREE')
    expect(el?.textContent).toBe('CQ')
    expect(el?.className).toContain('cq')
  })

  it('prints the CQ modifier so a directed call is not mistaken for a general one', () => {
    mount([station('DXONLY', { calling: null, cqDir: 'DX' })])
    const el = calling('DXONLY')
    expect(el?.textContent).toBe('CQ DX')
    expect(el?.className).toContain('cq')
    expect(el?.className).toContain('directed')
  })

  it('prints who they are working when mid-exchange', () => {
    mount([station('BUSY', { calling: 'K1ABC' })])
    const el = calling('BUSY')
    expect(el?.textContent).toBe('K1ABC')
    expect(el?.className).not.toContain('cq')
  })

  it('prints 73 when the last frame was a signoff', () => {
    mount([station('BYE73', { calling: 'K1ABC', signoff: true })])
    const el = calling('BYE73')
    expect(el?.textContent).toBe('73')
    expect(el?.className).toContain('signoff')
  })
})
