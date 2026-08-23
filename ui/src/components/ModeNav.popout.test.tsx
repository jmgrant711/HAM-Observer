// @vitest-environment jsdom
import { describe, it, expect, vi, afterEach } from 'vitest'
import { render, screen, fireEvent, cleanup } from '@testing-library/react'
import { ModeNav } from './ModeNav'
import { openPanelWindow } from '../api'
import { defaultState } from '../features/state'

vi.mock('../api', () => ({
  openPanelWindow: vi.fn(() => Promise.resolve()),
}))

afterEach(cleanup)

const enabled = defaultState().enabled

function mount() {
  return render(
    <ModeNav
      view="connect"
      mode="qso"
      enabled={enabled}
      onSelect={() => {}}
      tier="FT8"
      onDigitalMode={() => {}}
    />,
  )
}

describe('left-rail right-click opens a new window', () => {
  it('Connect right-click tears off Connect', () => {
    mount()
    fireEvent.contextMenu(screen.getByRole('button', { name: /Connect —/ }))
    expect(vi.mocked(openPanelWindow)).toHaveBeenCalledWith('connect')
  })

  it('FT right-click tears off Operate', () => {
    mount()
    fireEvent.contextMenu(screen.getByRole('button', { name: /FT weak-signal/ }))
    expect(vi.mocked(openPanelWindow)).toHaveBeenCalledWith('operate')
  })

  it('Settings does not pop out', () => {
    mount()
    vi.mocked(openPanelWindow).mockClear()
    fireEvent.contextMenu(screen.getByRole('button', { name: 'Settings' }))
    expect(vi.mocked(openPanelWindow)).not.toHaveBeenCalled()
  })
})
