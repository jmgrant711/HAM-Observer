// Left-rail section → torn-off window slug (open_panel_window / DetachedPanel).
// Settings stays in the main window (two Settings editors would fight). Tempo chat
// has no chrome-less panel yet.
import type { View } from './features/registry'

const VIEW_SLUG: Record<View, string | null> = {
  operate: 'operate',
  phone: 'phone',
  cw: 'cw',
  rtty: 'rtty',
  psk: 'psk',
  sstv: 'sstv',
  aprs: 'aprs',
  dmr: 'dmr',
  ysf: 'ysf',
  dstar: 'dstar',
  echolink: 'echolink',
  connect: 'connect',
  needed: 'needed',
  spots: 'spots',
  dxped: 'dxped',
  sats: 'sats',
  chat: null,
  fieldDay: 'fieldday',
  logbook: 'logbook',
  awards: 'awards',
  stats: 'stats',
  pota: 'pota',
  memories: 'memories',
  program: 'program',
  settings: null,
}

/** Panel slug for a left-rail section, or null if that section cannot pop out. */
export function popoutSlugForView(view: View): string | null {
  return VIEW_SLUG[view]
}

/** Panel slug for a Digital-group button (FT · Tempo · RTTY · …). */
export function popoutSlugForDigital(
  mode: 'digital' | 'tempo' | 'rtty' | 'psk' | 'sstv' | 'aprs',
): string | null {
  if (mode === 'digital') return 'operate'
  if (mode === 'tempo') return null
  return mode
}

export function popoutSlugForVoice(mode: 'dmr' | 'ysf' | 'dstar' | 'echolink'): string {
  return mode
}
