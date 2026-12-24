import { DeletionReview } from './DeletionReview'
import { RemoveFolderButton } from './RemoveFolder'
import { useState, useEffect } from 'react'
import { call } from '../api'
import { useDesktop } from '../app/workspace'
import { type Folder } from '../model'
import { Page, End, Field, Row, Meter, Banner, Check } from '../ui/kit'
import { percent } from '../ui/format'
import { useFormAction } from '../useFormAction'
import { Profile, profileName } from './FolderEditor'

export function FolderSettings({ item }: { item: Folder }) {
  const { go, t, route } = useDesktop()
  const { name, policy } = item
  const link = { name }
  return (
    <Page
      title={name}
      subtitle={t('폴더 설정', 'Folder settings')}
      actions={
        <>
          {!route.message && (
            <button className="link" onClick={() => go('edit', link)}>
              {t('기본 정보', 'Basic information')}
            </button>
          )}
          <End>
            {route.message ? (
              <button className="primary" onClick={() => go('details', link, true)}>
                {t('완료', 'Done')}
              </button>
            ) : (
              <button className="primary" onClick={() => go('limits', link)}>
                {t('성능 및 보관 설정', 'Performance and retention')}
              </button>
            )}
          </End>
        </>
      }
    >
      {route.message && <Banner tone="ok">{route.message}</Banner>}
      <DeletionReview item={item} />
      <Row label={t('성능 프로필', 'Profile')}>{profileName(policy.profile, t)}</Row>
      <Row label={t('송신 대역폭', 'Upload limit')}>
        {policy.bandwidth_kib
          ? policy.bandwidth_kib.toLocaleString() + ' KiB/s'
          : t('무제한', 'Unlimited')}
      </Row>
      <Row label={t('버전 보관 한도', 'History limit')}>
        {policy.history_mib.toLocaleString()} MiB
      </Row>
      <Row label={t('최소 여유 공간', 'Space reserve')}>
        {policy.reserve_mib.toLocaleString()} MiB
      </Row>
      {!route.message && (
        <div className="row folderActions">
          <button onClick={() => go('selection', link)}>
            {t('선택 동기화', 'Selective sync')}
          </button>
          <button onClick={() => go('share', link)}>{t('기기 공유', 'Share')}</button>
          <RemoveFolderButton item={item} />
        </div>
      )}
    </Page>
  )
}

export function Limits({ item }: { item: Folder }) {
  const { go, back, t, refresh } = useDesktop()
  const { name, policy } = item
  const [retention, setRetention] = useState(false)
  const [profile, change] = useState(policy.profile)
  const [eco, setEco] = useState(policy.auto_eco)
  const [band, setBand] = useState(String(policy.bandwidth_kib))
  const [limit, setLimit] = useState(String(policy.history_mib))
  const [space, setSpace] = useState(String(policy.reserve_mib))
  const [used, setUsed] = useState<number>()
  const { busy, error, perform } = useFormAction()
  useEffect(() => {
    let live = true
    call('history_bytes', { name }).then(
      (bytes) => {
        if (live) setUsed(bytes)
      },
      () => {
        if (live) setUsed(undefined)
      },
    )
    return () => {
      live = false
    }
  }, [name])
  const valid = (s: string, max: number) => /^\d+$/.test(s) && Number(s) <= max
  const canSave = valid(band, 2 ** 32) && valid(limit, 2 ** 36) && valid(space, 2 ** 36)
  const save = () =>
    perform(async () => {
      if (!canSave) return
      await call('policy', {
        name,
        policy: {
          ...policy,
          profile,
          auto_eco: eco,
          bandwidth_kib: Number(band),
          history_mib: Number(limit),
          reserve_mib: Number(space),
        },
      })
      await refresh()
      go(
        'folderSettings',
        { name, message: t('변경한 설정을 저장했습니다.', 'Settings saved.') },
        true,
      )
    })
  return (
    <Page
      title={
        retention ? t('버전 보관', 'Version retention') : t('성능 설정', 'Performance settings')
      }
      subtitle={name}
      actions={
        <>
          <button disabled={busy} onClick={() => (retention ? setRetention(false) : back())}>
            {retention ? t('이전', 'Previous') : t('취소', 'Cancel')}
          </button>
          <End>
            <button
              className="primary"
              disabled={busy || !(retention ? canSave : valid(band, 2 ** 32))}
              onClick={() => (retention ? save() : setRetention(true))}
            >
              {retention ? t('저장', 'Save') : t('다음', 'Next')}
            </button>
          </End>
        </>
      }
    >
      {retention ? (
        <>
          <Field label={t('보관 한도 MiB', 'Limit MiB')}>
            <input type="number" min={0} value={limit} onChange={(e) => setLimit(e.target.value)} />
          </Field>
          <Field label={t('최소 여유 MiB', 'Reserve MiB')}>
            <input type="number" min={0} value={space} onChange={(e) => setSpace(e.target.value)} />
          </Field>
          {used != null ? (
            <Meter
              label={t('보관 공간 사용량', 'History storage')}
              value={percent(used, Number(limit) * 1048576)}
              caption={
                (used / 1048576).toLocaleString(undefined, { maximumFractionDigits: 1 }) +
                ' MiB / ' +
                Number(limit).toLocaleString() +
                ' MiB'
              }
            />
          ) : (
            <small>
              {t('보관 공간 사용량을 확인할 수 없습니다.', 'Storage usage unavailable.')}
            </small>
          )}
        </>
      ) : (
        <>
          <Field label={t('프로필', 'Profile')}>
            <Profile value={profile} change={change} />
          </Field>
          <Field label={t('송신 KiB/s', 'Send KiB/s')}>
            <input type="number" min={0} value={band} onChange={(e) => setBand(e.target.value)} />
          </Field>
          <small>
            {t('0을 입력하면 속도를 제한하지 않습니다.', 'Enter 0 for unlimited bandwidth.')}
          </small>
          <Check checked={eco} change={setEco}>
            {t('배터리 사용 시 절전 모드', 'Use Eco on battery')}
          </Check>
        </>
      )}
      {error && <Banner tone="bad">{error}</Banner>}
    </Page>
  )
}
