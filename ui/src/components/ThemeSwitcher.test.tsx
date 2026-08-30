// @vitest-environment jsdom
import { describe, it, expect } from 'vitest'
import { render, screen } from '@testing-library/react'
import { ThemeSwitcher } from './ThemeSwitcher'

describe('ThemeSwitcher', () => {
  it('keeps Ham (black/red) and offers Olive (green/orange) with Light and Dark', () => {
    render(<ThemeSwitcher theme="ham" onChange={() => {}} />)
    const group = screen.getByRole('group', { name: 'Theme' })
    expect(group).toBeTruthy()
    expect(screen.getByRole('button', { name: 'Ham' }).getAttribute('aria-pressed')).toBe('true')
    expect(screen.getByRole('button', { name: 'Olive' }).getAttribute('aria-pressed')).toBe('false')
    expect(screen.getByRole('button', { name: 'Light' })).toBeTruthy()
    expect(screen.getByRole('button', { name: 'Dark' })).toBeTruthy()
  })
})
