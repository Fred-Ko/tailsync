import { useEffect, useState } from 'react'
import { call } from '../api'
import { browserLanguage, languagePreference } from '../language'
import { type T } from '../model'
import { useUpdates } from './useUpdates'

type Preference = 'theme' | 'lang' | 'checkUpdates'

function readPreference(key: Preference) {
  try {
    return localStorage.getItem(key)
  } catch {
    return null
  }
}

function parseTheme(value: string | null | undefined) {
  if (value === 'light' || value === 'dark' || value === 'system' || value === 'slate') return value
  return undefined
}

export function usePreferences(fail: (s: string) => void) {
  const [language, setLanguage] = useState(() => languagePreference(readPreference('lang')))
  const [system, setSystem] = useState(browserLanguage)
  const ko = (language === 'system' ? system : language) === 'ko'
  const [savedTheme, setSavedTheme] = useState(() => parseTheme(readPreference('theme')) ?? 'dark')
  const [preview, previewTheme] = useState<string>()
  const theme = parseTheme(preview) ?? savedTheme
  const themeChanged = theme !== savedTheme
  const t: T = (k, e) => (ko ? k : e)
  const [autostart, auto] = useState<boolean>()
  const [autoUpdate, setUpdates] = useState(() => readPreference('checkUpdates') === 'yes')
  const updates = useUpdates(autoUpdate)

  const persist = (key: Preference, value: string, korean = ko) => {
    try {
      localStorage.setItem(key, value)
    } catch {
      fail(
        korean
          ? '설정을 저장할 수 없어 이번 실행에만 적용합니다.'
          : 'Settings could not be saved. Changes apply to this session only.',
      )
    }
  }
  const lang = (value: string) => {
    const next = languagePreference(value)
    setLanguage(next)
    persist('lang', next, (next === 'system' ? system : next) === 'ko')
  }
  const applyTheme = () => {
    if (!themeChanged) return
    setSavedTheme(theme)
    previewTheme(undefined)
    persist('theme', theme)
  }
  const setAutoUpdate = (enabled: boolean) => {
    setUpdates(enabled)
    persist('checkUpdates', enabled ? 'yes' : 'no')
  }

  useEffect(() => {
    let active = true
    call('autostart').then(
      (value) => {
        if (active) auto(value)
      },
      () => {
        if (active) auto(undefined)
      },
    )
    return () => {
      active = false
    }
  }, [])
  useEffect(() => {
    const change = () => setSystem(browserLanguage())
    window.addEventListener('languagechange', change)
    return () => window.removeEventListener('languagechange', change)
  }, [])
  useEffect(() => {
    let active = true
    document.documentElement.lang = ko ? 'ko' : 'en'
    void call('locale', { ko }).catch((e) => {
      if (active) fail(String(e))
    })
    return () => {
      active = false
    }
  }, [ko, fail])
  useEffect(() => {
    if (theme !== 'system') {
      document.documentElement.dataset.theme = theme
      return
    }
    const media = matchMedia('(prefers-color-scheme: dark)')
    const apply = () => {
      document.documentElement.dataset.theme = media.matches ? 'dark' : 'light'
    }
    apply()
    media.addEventListener('change', apply)
    return () => media.removeEventListener('change', apply)
  }, [theme])

  const setAutostart = async (enable: boolean) => auto(await call('autostart', { enable }))
  return {
    ko,
    language,
    lang,
    theme,
    themeChanged,
    applyTheme,
    previewTheme,
    t,
    autostart,
    setAutostart,
    updates,
    autoUpdate,
    setAutoUpdate,
  }
}
export type Preferences = ReturnType<typeof usePreferences>
