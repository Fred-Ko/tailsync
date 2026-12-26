import { expect, it } from 'vitest'
import { languagePreference, systemLanguage } from './language'

it('한국어 언어 태그만 한국어로 선택한다', () => {
  for (const locale of ['ko', 'ko-KR', 'ko_KR.UTF-8', 'KO-kr']) {
    expect(systemLanguage(locale)).toBe('ko')
  }
  for (const locale of [undefined, '', 'en-US', 'en-KR', 'es-ES', 'kok-IN', 'C']) {
    expect(systemLanguage(locale)).toBe('en')
  }
})

it('기존 언어 선택을 보존하고 누락되거나 잘못된 설정은 시스템 언어를 따른다', () => {
  expect(languagePreference('ko')).toBe('ko')
  expect(languagePreference('en')).toBe('en')
  for (const saved of [null, 'system', '', 'unknown']) {
    expect(languagePreference(saved)).toBe('system')
  }
})
