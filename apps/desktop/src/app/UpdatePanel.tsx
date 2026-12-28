import { version } from '../../package.json'
import { confirmAction } from '../confirm'
import type { T } from '../model'
import { Banner, Check, Meter, Row } from '../ui/kit'
import { useDesktop } from './workspace'

function label(t: T, release: string) {
  const [base, build] = release.split('+build.')
  return build ? base + ' · ' + t('빌드 ', 'Build ') + build : release
}

function failure(t: T, reason: unknown) {
  switch (reason) {
    case 'busy':
      return t('업데이트 작업이 이미 진행 중입니다.', 'An update is already in progress.')
    case 'configure':
      return t(
        '자동 업데이트 설정을 적용할 수 없습니다. 앱을 다시 시작하세요.',
        'Could not apply update settings. Restart TailSync to try again.',
      )
    case 'disabled':
      return t(
        '이 설치 형식은 앱에서 업데이트할 수 없습니다.',
        'This installation does not support in-app updates.',
      )
    case 'stale':
      return t('업데이트 정보를 다시 확인하세요.', 'Check for updates again before installing.')
    case 'download':
      return t(
        '다운로드가 중단됐습니다. 연결을 확인하고 다시 시도하세요.',
        'Download interrupted. Check your connection and try again.',
      )
    case 'verification':
      return t(
        '업데이트를 검증할 수 없어 설치를 중단했습니다.',
        'The update could not be verified. Nothing was installed.',
      )
    case 'stop':
      return t(
        '동기화 엔진을 중지할 수 없습니다. 잠시 후 다시 시도하세요.',
        'Could not stop syncing. Try again in a moment.',
      )
    case 'install':
      return t(
        '설치하지 못했습니다. 디스크 공간과 권한을 확인하세요.',
        'Installation failed. Check available space and permissions.',
      )
    case 'recovery':
      return t(
        '설치 후 동기화를 재개하지 못했습니다. 앱을 다시 시작하세요.',
        'Installation failed and sync could not resume. Restart TailSync.',
      )
    default:
      return t(
        '업데이트를 확인하지 못했습니다. 연결을 확인하고 다시 시도하세요.',
        'Could not check for updates. Check your connection and try again.',
      )
  }
}

export function UpdatePanel() {
  const { prefs, t } = useDesktop()
  const { updates, updateMode, setUpdateMode } = prefs
  const { build, state, install, check } = updates
  const installing = state.stage === 'downloading' || state.stage === 'installing'
  const checking = state.stage === 'checking'
  const confirm = async () => {
    if (state.stage !== 'available') return
    const approved = await confirmAction(
      t,
      t(
        '다운로드와 서명 검증이 끝나면 동기화를 잠시 멈추고 앱을 다시 시작합니다.',
        'After the download and signature check, sync will pause briefly and TailSync will restart.',
      ),
      {
        title: t('설치할 버전', 'Install TailSync') + ' ' + label(t, state.version),
        accept: t('설치 후 재시작', 'Install and restart'),
        tone: 'primary',
      },
    )
    if (approved) await install()
  }
  return (
    <>
      <Row label={t('현재 버전', 'Installed')}>
        {build ? label(t, version + '+build.' + build) : version}
      </Row>
      {build ? (
        <>
          {state.stage === 'available' && (
            <Row label={t('새 버전', 'Available')} accent>
              {label(t, state.version)}
            </Row>
          )}
          {installing ? (
            state.stage === 'downloading' ? (
              <Meter
                label={t('업데이트 다운로드 중', 'Downloading update')}
                value={state.percent}
              />
            ) : (
              <output>{t('설치 후 다시 시작합니다…', 'Installing and restarting…')}</output>
            )
          ) : (
            <div className="row">
              {state.stage === 'available' ? (
                <button className="primary" onClick={() => void confirm()}>
                  {updateMode === 'install'
                    ? t('지금 설치', 'Install now')
                    : t('업데이트 설치', 'Install update')}
                </button>
              ) : (
                <button disabled={checking} onClick={() => void check()}>
                  {checking ? t('확인 중…', 'Checking…') : t('업데이트 확인', 'Check for updates')}
                </button>
              )}
              {state.stage === 'current' && (
                <output className="ok">{t('최신 버전입니다.', 'Up to date.')}</output>
              )}
            </div>
          )}
          {state.stage === 'failed' && <Banner tone="bad">{failure(t, state.reason)}</Banner>}
          <div className="updateOptions">
            <Check
              checked={updateMode !== 'off'}
              change={(enabled) => setUpdateMode(enabled ? 'check' : 'off')}
              disabled={checking || installing}
            >
              {t(
                '시작할 때와 하루에 한 번 업데이트 확인',
                'Check for updates at startup and daily',
              )}
            </Check>
            <Check
              checked={updateMode === 'install'}
              change={(enabled) => setUpdateMode(enabled ? 'install' : 'check')}
              disabled={installing}
            >
              {t('업데이트 자동 설치', 'Install updates automatically')}
            </Check>
            <small>
              {t(
                '창이 닫힌 상태로 동기화 작업이 30초간 없으면 서명 확인 후 설치하고 다시 시작합니다.',
                'TailSync verifies, installs, and restarts after 30 seconds with the window closed and sync idle.',
              )}
            </small>
          </div>
        </>
      ) : (
        build === null && (
          <small>
            {t(
              '배포용 앱에서 업데이트를 확인할 수 있습니다.',
              'Update checks are available in release builds.',
            )}
          </small>
        )
      )}
    </>
  )
}
