import { useEffect, useState } from 'react'
import { call, update } from '../api'
import { browserLanguage, languagePreference } from '../language'
import { type T } from '../model'

type Preference = 'theme' | 'lang' | 'checkUpdates'

function readPreference(key: Preference) {
  try {
    return localStorage.getItem(key)
  } catch {
    return null
  }
}

function initialTheme() {
  const saved = readPreference('theme')
  if (saved === 'light' || saved === 'dark' || saved === 'system') return saved
  if (saved === 'slate') return saved
  return 'dark'
}

export function usePreferences(fail: (s: string) => void) {
  const [language, setLanguage] = useState(() => languagePreference(readPreference('lang')))
  const [system, setSystem] = useState(browserLanguage)
  const ko = (language === 'system' ? system : language) === 'ko'
  const [theme, setTheme] = useState(initialTheme)
  const [preview, previewTheme] = useState<string>()
  const t: T = (k, e) => (ko ? k : e)
  const [autostart, auto] = useState<boolean>()
  const [channel, setChannel] = useState(false),
    [updateVersion, setUpdate] = useState(''),
    [autoUpdate, setUpdates] = useState(() => readPreference('checkUpdates') === 'yes')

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
  const appearance = (value: string) => {
    if (value !== 'system' && value !== 'light' && value !== 'dark' && value !== 'slate') return
    setTheme(value)
    persist('theme', value)
  }
  const setAutoUpdate = (enabled: boolean) => {
    setUpdates(enabled)
    persist('checkUpdates', enabled ? 'yes' : 'no')
  }

  useEffect(() => {
    let active = true
    call('channel').then(
      (value) => {
        if (active) setChannel(value)
      },
      () => {
        if (active) setChannel(false)
      },
    )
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
    if (channel && autoUpdate) {
      let active = true
      const check = () =>
        update(false)
          .then((v) => {
            if (active) setUpdate(v || '')
          })
          .catch((e) => {
            if (active) fail(String(e))
          })
      void check()
      const timer = setInterval(check, 86400000)
      return () => {
        active = false
        clearInterval(timer)
      }
    }
  }, [channel, autoUpdate, fail])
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
    const current = preview ?? theme
    const media = matchMedia('(prefers-color-scheme: dark)')
    const apply = () => {
      document.documentElement.dataset.theme =
        current === 'system' ? (media.matches ? 'dark' : 'light') : current
    }
    apply()
    media.addEventListener('change', apply)
    return () => media.removeEventListener('change', apply)
  }, [theme, preview])

  const setAutostart = async (enable: boolean) => auto(await call('autostart', { enable }))
  return {
    ko,
    language,
    lang,
    theme,
    appearance,
    previewTheme,
    t,
    autostart,
    setAutostart,
    channel,
    updateVersion,
    autoUpdate,
    setAutoUpdate,
  }
}
export type Preferences = ReturnType<typeof usePreferences>
