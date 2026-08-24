import { describe, expect, it } from 'vitest'
import { popoutSlugForDigital, popoutSlugForView } from './navPopout'

describe('left-rail pop-out slugs', () => {
  it('opens the sections that have a chrome-less panel', () => {
    expect(popoutSlugForView('operate')).toBe('operate')
    expect(popoutSlugForView('connect')).toBe('connect')
    expect(popoutSlugForView('needed')).toBe('needed')
    expect(popoutSlugForView('logbook')).toBe('logbook')
    expect(popoutSlugForView('phone')).toBe('phone')
    expect(popoutSlugForView('cw')).toBe('cw')
    expect(popoutSlugForView('dmr')).toBe('dmr')
    expect(popoutSlugForView('echolink')).toBe('echolink')
  })

  it('does not pop Settings or Tempo chat', () => {
    expect(popoutSlugForView('settings')).toBeNull()
    expect(popoutSlugForView('chat')).toBeNull()
    expect(popoutSlugForDigital('tempo')).toBeNull()
  })

  it('FT in the Digital group tears off the Operate cockpit', () => {
    expect(popoutSlugForDigital('digital')).toBe('operate')
    expect(popoutSlugForDigital('rtty')).toBe('rtty')
  })
})
