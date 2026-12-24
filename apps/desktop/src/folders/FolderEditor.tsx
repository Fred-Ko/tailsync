import { Pause } from 'lucide-react'
import { Sharing } from './Sharing'
import { useLayoutEffect, useRef, useState } from 'react'
import { open } from '@tauri-apps/plugin-dialog'
import { call, engine } from '../api'
import { RemoveFolderButton } from './RemoveFolder'
import { useDesktop } from '../app/workspace'
import { defaults, modeName, type Folder, type Policy, type T } from '../model'
import { useFormAction } from '../useFormAction'
import { Page, End, Row, Field, Select, FolderIcon, Banner, Check } from '../ui/kit'

export function profileName(profile: Policy['profile'], t: T) {
  return {
    performance: t('성능', 'Performance'),
    balanced: t('균형', 'Balanced'),
    eco: t('절전', 'Eco'),
  }[profile]
}
export function Profile({
  value,
  change,
}: {
  value: Policy['profile']
  change: (profile: Policy['profile']) => void
}) {
  const { t } = useDesktop()
  return (
    <Select>
      <select value={value} onChange={(e) => change(e.target.value as Policy['profile'])}>
        {(['performance', 'balanced', 'eco'] as const).map((p) => (
          <option key={p} value={p}>
            {profileName(p, t)}
          </option>
        ))}
      </select>
    </Select>
  )
}

export function FolderEditor({ item }: { item?: Folder }) {
  const { t, go, back, route, refresh, data } = useDesktop()
  const [root, setRoot] = useState(item?.root ?? '')
  const [name, setName] = useState(item?.name ?? '')
  const [policy, setPolicy] = useState(item?.policy ?? defaults)
  const [sharing, setSharing] = useState(false)
  const picker = useRef<HTMLButtonElement>(null)
  useLayoutEffect(() => {
    const opener = document.activeElement
    picker.current?.focus({ preventScroll: true })
    return () => {
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus({ preventScroll: true })
    }
  }, [])
  const [review, reviewing] = useState(false)
  const { busy, error, perform } = useFormAction()
  const choose = () =>
    perform(async () => {
      const path = await open({
        directory: true,
        multiple: false,
        title: t('로컬 폴더 선택', 'Choose folder'),
      })
      if (path) {
        setRoot(path)
        if (!name.trim() || name === root.split(/[\\/]/).at(-1))
          setName(path.split(/[\\/]/).at(-1) ?? '')
      }
    })
  const save = () =>
    perform(async () => {
      const share = name.trim()
      if (!root || !share || !review) return
      if (item) await call('policy', { name: item.name, policy })
      else await call('add', { root, name: share, policy, pairing: null })
      await refresh()
      if (route.device && !item)
        go('share', { name: share, device: route.device, port: route.port }, true)
      else
        go('home', {
          name: share,
          message: item
            ? t('폴더 설정을 저장했습니다.', 'Folder settings saved.')
            : t('폴더를 등록했습니다.', 'Folder added.'),
        })
    })
  if (sharing && item)
    return (
      <Sharing
        item={item}
        draft={JSON.stringify(policy) === JSON.stringify(item.policy) ? undefined : policy}
        cancel={() => setSharing(false)}
      />
    )
  if (review)
    return (
      <Page
        title={item ? t('폴더 변경 확인', 'Review changes') : t('폴더 등록 확인', 'Confirm folder')}
        subtitle={t('2 / 2 · 등록할 내용', '2 / 2 · Review')}
        actions={
          <>
            <button disabled={busy} onClick={() => reviewing(false)}>
              {t('이전', 'Previous')}
            </button>
            <End>
              <button className="primary" disabled={busy} onClick={save}>
                {busy ? '…' : item ? t('저장', 'Save') : t('등록', 'Register')}
              </button>
            </End>
          </>
        }
      >
        <div className="row">
          <FolderIcon size={42} />
          <h2>{name.trim()}</h2>
        </div>
        <Row label={t('저장 위치', 'Location')}>{root}</Row>
        <Row label={t('동기화 방향', 'Direction')}>{modeName(policy.mode, t)}</Row>
        {item ? (
          <Row label={t('성능 프로필', 'Profile')}>{profileName(policy.profile, t)}</Row>
        ) : (
          <div className="banner muted">
            <Pause size={18} />
            {t(
              '기기를 연결하기 전까지 파일을 보내지 않습니다.',
              'Files stay on this device until you connect a peer.',
            )}
          </div>
        )}
        {error && <Banner tone="bad">{error}</Banner>}
      </Page>
    )
  return (
    <Page
      title={item ? t('폴더 편집', 'Edit folder') : t('폴더 추가', 'Add folder')}
      subtitle={t('1 / 2 · 기본 정보', '1 / 2 · Basic information')}
      actions={
        <>
          <button disabled={busy} onClick={back}>
            {t('취소', 'Cancel')}
          </button>
          {item && <RemoveFolderButton item={item} disabled={busy} />}
          {item && (
            <button disabled={busy} onClick={() => setSharing(true)}>
              {t('기기 공유', 'Share folder')}
            </button>
          )}
          <End>
            <button
              className="primary"
              disabled={busy || !root || !name.trim()}
              onClick={() => reviewing(true)}
            >
              {t('다음', 'Next')}
            </button>
          </End>
        </>
      }
    >
      <Field label={t('로컬 폴더', 'Local folder')}>
        <button
          disabled={!!item || busy}
          ref={picker}
          onClick={choose}
          className="input"
          title={root}
        >
          {root || t('폴더 선택', 'Choose folder')}
        </button>
      </Field>
      <Field label={t('공유 이름', 'Share name')}>
        <input
          value={name}
          disabled={!!item || busy}
          placeholder={t('폴더 이름', 'Folder name')}
          onChange={(e) => setName(e.target.value)}
        />
      </Field>
      <Field label={t('동기화 방향', 'Direction')}>
        <Select>
          <select
            value={policy.mode}
            onChange={(e) => setPolicy({ ...policy, mode: e.target.value as Policy['mode'] })}
          >
            {(['two-way', 'send-only', 'receive-only'] as const).map((m) => (
              <option key={m} value={m}>
                {modeName(m, t)}
              </option>
            ))}
          </select>
        </Select>
      </Field>
      <Field label={t('성능 프로필', 'Profile')}>
        <Profile value={policy.profile} change={(profile) => setPolicy({ ...policy, profile })} />
      </Field>
      {item && (
        <div className="row">
          <Check checked={!policy.paused} change={(v) => setPolicy({ ...policy, paused: !v })}>
            {t('동기화 사용', 'Enable sync')}
          </Check>
          <button
            className="link"
            disabled={busy || data.settings.paused || item.policy.paused}
            onClick={() =>
              perform(async () => {
                await engine('scan', { name: item.name, verify: true })
                go('traffic', { name: item.name }, true)
              })
            }
          >
            {t('무결성 검사', 'Verify files')}
          </button>
        </div>
      )}
      {error && <Banner tone="bad">{error}</Banner>}
    </Page>
  )
}
