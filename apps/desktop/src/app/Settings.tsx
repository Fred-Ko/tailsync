import { useEffect, useState } from 'react'
import { RefreshCw } from 'lucide-react'
import { version } from '../../package.json'
import { update } from '../api'
import { confirmAction } from '../confirm'
import { AppIcon, Banner, Check, End, Field, FolderIcon, Meter, Page, Row, Select } from '../ui/kit'
import { useDesktop } from './workspace'

function ThemeChoices() {
  const { t } = useDesktop()
  return (
    <>
      <option value="dark">{t('앰버 다크', 'Amber dark')}</option>
      <option value="slate">{t('슬레이트 다크', 'Slate dark')}</option>
      <option value="light">{t('라이트', 'Light')}</option>
      <option value="system">{t('시스템 설정', 'System')}</option>
    </>
  )
}

export function SettingsPage() {
  const { t, prefs, go, route, run, say } = useDesktop()
  const { language, lang, autostart, setAutostart, theme, channel, autoUpdate, setAutoUpdate } =
    prefs
  if (route.view === 'theme') return <Theme />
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
        {channel && (
          <Check checked={autoUpdate} change={setAutoUpdate}>
            {t('자동으로 업데이트 확인', 'Check for updates automatically')}
          </Check>
        )}
      </Page>
    )
  if (route.view === 'about')
    return (
      <Page title={t('정보', 'About')} subtitle="TailSync" tools={<AppIcon size={36} />}>
        <Row label={t('버전', 'Version')}>{version}</Row>
        <Row label={t('서명된 업데이트', 'Updates')}>
          {channel ? (
            <button
              onClick={() =>
                run(async () => {
                  const next = await update(false)
                  if (!next) say(t('최신 버전입니다.', 'Up to date.'))
                  else if (
                    await confirmAction(t, next + t(' 버전을 설치할까요?', ' · Install update?'))
                  )
                    await update(true)
                })
              }
            >
              {t('업데이트 확인', 'Check for updates')}
            </button>
          ) : (
            t('배포 채널 미설정', 'No release channel')
          )}
        </Row>
        <small>
          {t(
            '창을 닫아도 동기화는 계속됩니다. 종료하려면 트레이 메뉴를 사용하세요.',
            'Sync continues after closing the window. Quit from the tray menu.',
          )}
        </small>
        <button onClick={() => go('identity')}>{t('이 기기 지문', 'My fingerprint')}</button>
      </Page>
    )
  return (
    <Page
      title={t('일반 설정', 'General settings')}
      subtitle="TailSync"
      actions={
        <End>
          <button className="primary" onClick={() => go('theme')}>
            {t('테마 선택', 'Choose theme')}
          </button>
        </End>
      }
    >
      <Field label={t('언어', 'Language')}>
        <Select>
          <select value={language} onChange={(e) => lang(e.target.value)}>
            <option value="system">{t('시스템 언어', 'System language')}</option>
            <option value="en">English</option>
            <option value="ko">한국어</option>
          </select>
        </Select>
      </Field>
      <Field label={t('화면 테마', 'Appearance')}>
        <Select>
          <select value={theme} onChange={(e) => go('theme', { message: e.target.value })}>
            <ThemeChoices />
          </select>
        </Select>
      </Field>
      <Check
        checked={!!autostart}
        disabled={autostart === undefined}
        change={(v) => run(() => setAutostart(v))}
      >
        {t('로그인 시 실행', 'Launch at login')}
      </Check>
      <small>{t('테마는 이 기기에만 적용됩니다.', 'The theme applies to this device only.')}</small>
    </Page>
  )
}

function Theme() {
  const { prefs, t, route, back } = useDesktop()
  const { theme, previewTheme, appearance } = prefs
  const [value, change] = useState(route.message ?? theme)
  const [applied, setApplied] = useState(false)
  useEffect(() => {
    previewTheme(value)
    return () => previewTheme(undefined)
  }, [value, previewTheme])
  const names: Record<string, string> = {
    dark: t('앰버 다크', 'Amber dark'),
    slate: t('슬레이트 다크', 'Slate dark'),
    light: t('라이트', 'Light'),
    system: t('시스템', 'System'),
  }
  return (
    <Page
      title={t('화면 테마', 'Appearance')}
      subtitle={t('환경설정 · 일반', 'Preferences · General')}
      actions={
        applied ? (
          <End>
            <button className="primary" onClick={back}>
              {t('완료', 'Done')}
            </button>
          </End>
        ) : (
          <>
            <button onClick={back}>{t('취소', 'Cancel')}</button>
            <End>
              <button
                className="primary"
                onClick={() => {
                  appearance(value)
                  setApplied(true)
                }}
              >
                {t('적용', 'Apply')}
              </button>
            </End>
          </>
        )
      }
    >
      <Field label={t('테마', 'Theme')}>
        <Select>
          <select
            value={value}
            onChange={(e) => {
              setApplied(false)
              change(e.target.value)
            }}
          >
            <ThemeChoices />
          </select>
        </Select>
      </Field>
      <div className="row">
        <FolderIcon size={32} />
        <h2>Projects</h2>
        <End>
          <small className="progressColor row">
            <RefreshCw size={15} />
            {t('동기화 중', 'Syncing')}
          </small>
        </End>
      </div>
      <Meter label="guide.pdf" value={68} caption="12.4 MB / 18.2 MB" />
      {applied ? (
        <Banner tone="ok">{names[value] + t(' 테마를 적용했습니다.', ' theme applied.')}</Banner>
      ) : (
        <small>{t('테마를 선택하면 미리 볼 수 있습니다.', 'Select a theme to preview it.')}</small>
      )}
    </Page>
  )
}
