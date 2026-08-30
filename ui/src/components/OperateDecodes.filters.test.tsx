// @vitest-environment jsdom
//
// The Band Activity filter chip comes back from storage on mount — and the Rx Frequency
// panes, which are the SAME component locked to the 'rx' filter, must not write over it.
// That is the one way a single shared key could go wrong here, so it is pinned.
import { describe, it, expect, beforeAll, beforeEach, afterEach, vi } from 'vitest'
import { render, screen, fireEvent, cleanup } from '@testing-library/react'
import { OperateDecodes } from './OperateDecodes'
import { DECODE_FILTER_KEY, loadDecodeFilter } from '../operateFilters'
import type { DecodeRow } from '../types'

vi.mock('../api', () => ({ openQrzPage: vi.fn() }))

const decode = (over: Partial<DecodeRow> = {}): DecodeRow => ({
  from: 'W1AW',
  snr: -12,
  dtSec: 0.2,
  freqHz: 1200,
  message: 'CQ W1AW FN31',
  isCq: true,
  directedToMe: false,
  worked: false,
  tier: 'FT8',
  rv: 0, // decoded from the initial transmission, no HARQ combining
  ...over,
})

function mount(props: Partial<React.ComponentProps<typeof OperateDecodes>> = {}) {
  return render(
    <OperateDecodes
      decodes={[decode()]}
      slot={100}
      rxOffsetHz={1200}
      band="20m"
      tier="FT8"
      harqRescues={0}
      onCall={() => {}}
      {...props}
    />,
  )
}

// Exact name: '−B4' is a prefix of '−B4b', and 'CQ' of 'CQ+73'.
const chip = (label: string) => screen.getByRole('button', { name: (n) => n === label })
const pressed = (label: string) => chip(label).getAttribute('aria-pressed')

function openFilters() {
  const btn = screen.getByRole('button', { name: 'Filter decodes' })
  fireEvent.pointerDown(btn)
  fireEvent.click(btn)
}

beforeAll(() => {
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver
})

beforeEach(() => localStorage.clear())
afterEach(cleanup)

describe('Band Activity chip initializes from storage', () => {
  it('defaults to All when nothing is stored', () => {
    mount()
    openFilters()
    expect(pressed('All')).toBe('true')
    expect(pressed('CQ')).toBe('false')
  })

  it('comes up on the stored chip', () => {
    localStorage.setItem(DECODE_FILTER_KEY, 'b4')
    mount()
    openFilters()
    expect(pressed('B4')).toBe('true')
    expect(pressed('All')).toBe('false')
  })

  it('falls back to All on an unknown stored chip', () => {
    localStorage.setItem(DECODE_FILTER_KEY, 'dxped')
    mount()
    openFilters()
    expect(pressed('All')).toBe('true')
  })

  it('writes the chip the operator clicks, and survives a remount', () => {
    mount()
    openFilters()
    fireEvent.click(chip('CQ'))
    expect(loadDecodeFilter()).toBe('cq')
    cleanup()
    mount() // a fresh component, as after a restart
    openFilters()
    expect(pressed('CQ')).toBe('true')
  })

  it('the CQ+73 chip (tester request) sits in the bar and persists like any other', () => {
    mount()
    openFilters()
    fireEvent.click(chip('CQ+73'))
    expect(loadDecodeFilter()).toBe('cq73')
    cleanup()
    mount()
    openFilters()
    expect(pressed('CQ+73')).toBe('true')
    expect(pressed('CQ')).toBe('false') // its own state, not an alias of CQ
  })
})

describe('the −B4 / −B4b modifiers (other-band vs this-band)', () => {
  const rows = [
    decode({ from: 'W1AW', message: 'CQ W1AW FN31', worked: false }),
    decode({ from: 'PD2BS', message: 'CQ PD2BS JO21', freqHz: 900, worked: true, workedBand: false }),
    decode({ from: 'K1ABC', message: 'CQ K1ABC FN42', freqHz: 1500, worked: true, workedBand: true }),
  ]

  it('both off shows other-band B4 and this-band B4b together', () => {
    mount({ decodes: rows })
    openFilters()
    expect(pressed('−B4')).toBe('false')
    expect(pressed('−B4b')).toBe('false')
    expect(screen.queryByText(/PD2BS/)).not.toBeNull()
    expect(screen.queryByText(/K1ABC/)).not.toBeNull()
    expect(screen.getByText('B4b')).toBeTruthy()
  })

  it('−B4 hides other-band B4 and leaves this-band B4b', () => {
    mount({ decodes: rows })
    openFilters()
    fireEvent.click(chip('CQ'))
    fireEvent.click(chip('−B4'))
    expect(screen.queryByText(/W1AW/)).not.toBeNull()
    expect(screen.queryByText(/PD2BS/)).toBeNull()
    expect(screen.queryByText(/K1ABC/)).not.toBeNull()
  })

  it('−B4b hides this-band B4b and leaves other-band B4', () => {
    mount({ decodes: rows })
    openFilters()
    fireEvent.click(chip('CQ'))
    fireEvent.click(chip('−B4b'))
    expect(screen.queryByText(/W1AW/)).not.toBeNull()
    expect(screen.queryByText(/PD2BS/)).not.toBeNull()
    expect(screen.queryByText(/K1ABC/)).toBeNull()
  })

  it('both on hides every B4; both persist; idle on the B4 chip', () => {
    mount({ decodes: rows })
    openFilters()
    fireEvent.click(chip('−B4'))
    fireEvent.click(chip('−B4b'))
    cleanup()
    mount({ decodes: rows })
    openFilters()
    expect(pressed('−B4')).toBe('true')
    expect(pressed('−B4b')).toBe('true')
    fireEvent.click(chip('B4'))
    expect((chip('−B4') as HTMLButtonElement).disabled).toBe(true)
    expect((chip('−B4b') as HTMLButtonElement).disabled).toBe(true)
    expect(screen.queryByText(/PD2BS/)).not.toBeNull()
    expect(screen.queryByText(/K1ABC/)).not.toBeNull()
  })
})

describe('the wildcard call-hide (VP8* etc.)', () => {
  const rows = [
    decode({ from: 'W1AW', message: 'CQ W1AW FN31' }),
    decode({ from: 'VP8PJ', message: 'CQ VP8PJ', freqHz: 900 }),
  ]

  it('hides calls matching a stored prefix, keeps the rest', () => {
    localStorage.setItem('sloctop.decodes.hideCalls', 'VP8*')
    mount({ decodes: rows })
    expect(screen.queryByText(/W1AW/)).not.toBeNull()
    expect(screen.queryByText(/VP8PJ/)).toBeNull()
    localStorage.clear()
  })

  it('never hides the station being worked', () => {
    localStorage.setItem('sloctop.decodes.hideCalls', 'VP8*')
    mount({ decodes: rows, selectedCall: 'VP8PJ' })
    expect(screen.queryByText(/VP8PJ/)).not.toBeNull()
    localStorage.clear()
  })
})

describe('the −Conf modifier (hide confirmed on this band)', () => {
  const rows = [
    decode({ from: 'W1AW', message: 'CQ W1AW FN31', confirmedBand: false }),
    decode({ from: 'DL1ABC', message: 'CQ DL1ABC JO31', freqHz: 900, confirmedBand: true }),
  ]

  it('hides confirmed-on-band stations only when toggled', () => {
    mount({ decodes: rows })
    expect(screen.queryByText(/DL1ABC/)).not.toBeNull() // shown by default
    openFilters()
    fireEvent.click(chip('−Conf'))
    expect(screen.queryByText(/DL1ABC/)).toBeNull() // confirmed here → gone
    expect(screen.queryByText(/W1AW/)).not.toBeNull() // still-needed → stays
  })

  it('never hides the working partner', () => {
    mount({ decodes: rows, selectedCall: 'DL1ABC' })
    openFilters()
    fireEvent.click(chip('−Conf'))
    expect(screen.queryByText(/DL1ABC/)).not.toBeNull()
  })
})

describe('the −Blk modifier (blocklist display half)', () => {
  const rows = [
    decode({ from: 'W1AW', message: 'CQ W1AW FN31' }),
    decode({ from: 'PD2BS', message: 'CQ PD2BS JO21', freqHz: 900 }),
  ]

  it('hides blocked calls only when toggled; dims them otherwise', () => {
    mount({ decodes: rows, ignoredCalls: new Set(['PD2BS']) })
    expect(screen.queryByText(/PD2BS/)).not.toBeNull() // default: dimmed, still visible
    openFilters()
    fireEvent.click(chip('−Blk'))
    expect(screen.queryByText(/PD2BS/)).toBeNull()
    expect(screen.queryByText(/W1AW/)).not.toBeNull()
  })

  it('never hides the station mid-QSO, blocked or not', () => {
    mount({ decodes: rows, ignoredCalls: new Set(['PD2BS']), selectedCall: 'PD2BS' })
    openFilters()
    fireEvent.click(chip('−Blk'))
    expect(screen.queryByText(/PD2BS/)).not.toBeNull()
  })
})

describe('the empty state says WHICH kind of empty (the field-report blinder)', () => {
  it('a filter hiding a non-empty history names the filter, never "No decodes yet"', () => {
    // Rows exist but none are directed to me: with "To me" lit the old copy claimed
    // "No decodes yet — waiting for the next slot", which read as a dead decoder.
    mount({ decodes: [decode({ directedToMe: false })] })
    openFilters()
    fireEvent.click(chip('To me'))
    expect(screen.queryByText('No decodes yet')).toBeNull()
    expect(screen.queryByText(/Nothing matches/)).not.toBeNull()
    expect(screen.queryByText(/hidden by the current filter/)).not.toBeNull()
  })

  it('a genuinely empty history keeps the original first-run copy', () => {
    mount({ decodes: [] })
    expect(screen.queryByText('No decodes yet')).not.toBeNull()
    expect(screen.queryByText(/Nothing matches/)).toBeNull()
  })
})

describe('the locked Rx Frequency pane cannot clobber the Band Activity chip', () => {
  it('renders no filter bar and leaves the stored chip untouched', () => {
    localStorage.setItem(DECODE_FILTER_KEY, 'cq')
    // Exactly how OperateCockpit mounts the Rx Frequency pane.
    mount({ lockedFilter: 'rx', compact: true, title: 'Rx Frequency' })
    expect(screen.queryByRole('button', { name: 'All' })).toBeNull()
    expect(screen.queryByRole('button', { name: 'On RX' })).toBeNull()
    expect(loadDecodeFilter()).toBe('cq')
  })
})
