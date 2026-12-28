import { type KeyboardEvent, useEffect, useRef } from 'react'
import { UpdatePanel } from './UpdatePanel'
import { AppIcon, Check, End, Field, Page, Row, Select } from '../ui/kit'
import { useDesktop } from './workspace'

export function SettingsPage() {
  const { t, prefs, go, route, run } = useDesktop()
  const { language, lang, autostart, setAutostart, updates } = prefs
  if (route.view === 'alerts')
    return (
      <Page
        title={t('알림', 'Notifications')}
        subtitle="TailSync"
        actions={
          <End>
            <button className="primary" onClick={() => go('requests')}>
              {t('받은 공유 요청', 'Incoming requests')}
            </button>
          </End>
        }
      >
        <Row label={t('공유 요청', 'Invitations')}>
          {t('트레이 및 시스템 알림', 'Tray and system notifications')}
        </Row>
        <small>
          {t(
            '공유 요청 알림을 누르면 요청을 검토할 수 있습니다. 알림 허용 여부는 운영체제 설정에서 관리하세요.',
            'Click an invitation notification to review it. Notification permissions are managed by your operating system.',
          )}
        </small>
      </Page>
    )
  if (route.view === 'about')
    return (
      <Page title={t('정보', 'About')} subtitle="TailSync" tools={<AppIcon size={36} />}>
        <UpdatePanel />
        <small>
          {t(
            '창을 닫아도 동기화는 계속됩니다. 종료하려면 트레이 메뉴를 사용하세요.',
            'Sync continues after closing the window. Quit from the tray menu.',
          )}
        </small>
        <div className="row">
          <button onClick={() => go('identity')}>{t('이 기기 지문', 'My fingerprint')}</button>
        </div>
      </Page>
    )
  return (
    <Page title={t('일반 설정', 'General settings')} subtitle="TailSync">
      <Field label={t('언어', 'Language')}>
        <Select>
          <select value={language} onChange={(e) => lang(e.target.value)}>
            <option value="system">{t('시스템 언어', 'System language')}</option>
            <option value="en">English</option>
            <option value="ko">한국어</option>
          </select>
        </Select>
      </Field>
      <ThemeField />
      <Check
        checked={!!autostart}
        disabled={autostart === undefined}
        change={(v) => run(() => setAutostart(v))}
      >
        {t('로그인 시 실행', 'Launch at login')}
      </Check>
      {updates.state.stage === 'available' && (
        <div className="row">
          <button className="link accent" onClick={() => go('about')}>
            {t('새 업데이트 보기', 'View available update')}
          </button>
        </div>
      )}
    </Page>
  )
}

function ThemeField() {
  const { prefs, t } = useDesktop()
  const { theme, themeChanged, previewTheme, applyTheme } = prefs
  const picker = useRef<HTMLSelectElement>(null)
  useEffect(() => () => previewTheme(undefined), [previewTheme])

  const cancel = () => {
    previewTheme(undefined)
    picker.current?.focus()
  }
  const apply = () => {
    applyTheme()
    picker.current?.focus()
  }
  const cancelOnEscape = (event: KeyboardEvent) => {
    if (event.key !== 'Escape' || !themeChanged || event.nativeEvent.isComposing) return
    event.preventDefault()
    cancel()
  }

  return (
    <fieldset className="field themeField" aria-labelledby="themeLabel">
      <span>
        <label id="themeLabel" htmlFor="theme">
          {t('화면 테마', 'Appearance')}
        </label>
      </span>
      <div>
        <Select>
          <span className="themeSample" data-system={theme === 'system'} aria-hidden="true" />
          <select
            id="theme"
            ref={picker}
            aria-describedby="themeHint"
            value={theme}
            onChange={(event) => previewTheme(event.target.value)}
            onKeyDown={cancelOnEscape}
          >
            <option value="dark">{t('앰버 다크', 'Amber dark')}</option>
            <option value="slate">{t('슬레이트 다크', 'Slate dark')}</option>
            <option value="light">{t('라이트', 'Light')}</option>
            <option value="system">{t('시스템 설정', 'System')}</option>
          </select>
        </Select>
        <div className="row themeActions">
          <small className="grow">
            <output id="themeHint" htmlFor="theme">
              {themeChanged
                ? t('미리 보는 중', 'Previewing theme')
                : t('이 기기에만 적용됩니다.', 'Applies to this device only.')}
            </output>
          </small>
          {themeChanged && (
            <>
              <button onClick={cancel} onKeyDown={cancelOnEscape}>
                {t('취소', 'Cancel')}
              </button>
              <button className="primary" onClick={apply} onKeyDown={cancelOnEscape}>
                {t('적용', 'Apply')}
              </button>
            </>
          )}
        </div>
      </div>
    </fieldset>
  )
}
