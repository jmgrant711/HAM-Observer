import { useCallback, useEffect, useState } from 'react'

export type Theme = 'light' | 'dark' | 'ham' | 'olive'

const STORAGE_KEY = 'tempo-theme'

const THEMES: readonly Theme[] = ['light', 'dark', 'ham', 'olive']

function readInitial(): Theme {
  const saved = localStorage.getItem(STORAGE_KEY)
  if (saved && (THEMES as readonly string[]).includes(saved)) return saved as Theme
  // the amber theme was removed — migrate any saved value to dark so it doesn't recur
  if (saved === 'amber') {
    localStorage.setItem(STORAGE_KEY, 'dark')
    return 'dark'
  }
  // SLOCTOP default: black/red shack look
  return 'ham'
}

export function useTheme(): [Theme, (t: Theme) => void] {
  const [theme, setThemeState] = useState<Theme>(readInitial)

  useEffect(() => {
    document.documentElement.setAttribute('data-theme', theme)
    localStorage.setItem(STORAGE_KEY, theme)
  }, [theme])

  const setTheme = useCallback((t: Theme) => setThemeState(t), [])
  return [theme, setTheme]
}
