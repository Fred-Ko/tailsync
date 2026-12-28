export type Language = 'ko' | 'en'
export type LanguagePreference = Language | 'system'

const englishNumber = new Intl.NumberFormat('en')

export function englishCount(count: number, noun: 'change' | 'file' | 'folder' | 'item' | 'rule') {
  return `${englishNumber.format(count)} ${noun}${count === 1 ? '' : 's'}`
}

export function languagePreference(value: string | null): LanguagePreference {
  return value === 'ko' || value === 'en' ? value : 'system'
}

export function systemLanguage(locale?: string): Language {
  return /^ko(?:[-_.@]|$)/i.test(locale ?? '') ? 'ko' : 'en'
}

export function browserLanguage(): Language {
  if (typeof navigator === 'undefined') return 'en'
  return systemLanguage(navigator.languages?.[0] || navigator.language)
}

export function uiText(korean: string, english: string): string {
  return typeof document !== 'undefined' && document.documentElement.lang === 'ko'
    ? korean
    : english
}
