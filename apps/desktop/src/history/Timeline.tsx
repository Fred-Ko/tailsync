import { useEffect, useState } from 'react'
import { engine } from '../api'
import { useDesktop } from '../app/workspace'
import type { Comparison, Version } from '../model'
import { useFormAction } from '../useFormAction'
import { Banner, End, Page, Row } from '../ui/kit'
import { amount, moment } from '../ui/format'
import { FolderPicker } from './FolderPicker'

type Props = {
  name: string
  version: Version
  conflicts: boolean
  close: () => void
  done: (message: string) => void
}
export function Timeline({ name, version: v, conflicts, close, done }: Props) {
  const { t, local, prefs, refresh } = useDesktop()
  const { busy, error, perform } = useFormAction()
  const [comparison, setComparison] = useState<Comparison>()
  const [failure, fail] = useState('')
  const [keep, confirm] = useState<boolean>()
  useEffect(() => {
    let current = true
    engine('compare', { name, id: v.id }).then(
      (value) => {
        if (current) setComparison(value)
      },
      (e) => {
        if (current) fail(String(e))
      },
    )
    return () => {
      current = false
    }
  }, [name, v.id])
  const timestamp = moment(v.time, prefs.ko)
  if (keep !== undefined) {
    const submit = () =>
      perform(async () => {
        await engine('restore', { name, id: v.id, keep })
        await refresh()
        done(
          keep
            ? v.path + t('의 현재 버전을 유지했습니다.', ' · Kept current version.')
            : t('복구가 완료되었습니다.', 'Version restored.'),
        )
      })
    return (
      <Page
        title={
          keep
            ? t('현재 버전을 유지할까요?', 'Keep this version?')
            : t('보관본으로 복구할까요?', 'Restore the archived version?')
        }
        subtitle={name + ' / ' + v.path}
        actions={
          <>
            <button disabled={busy} onClick={() => confirm(undefined)}>
              {t('취소', 'Cancel')}
            </button>
            <End>
              <button disabled={busy} className="primary" onClick={submit}>
                {keep ? t('확인', 'Confirm') : t('복구 확인', 'Confirm restore')}
              </button>
            </End>
          </>
        }
      >
        {keep ? (
          <>
            <Row label={t('선택한 버전', 'Selected')}>{local}</Row>
            <Row label={t('파일', 'File')}>{v.path}</Row>
            <small>
              {t(
                '상대 기기의 수정본은 버전 기록에 남습니다.',
                'The other version remains in history.',
              )}
            </small>
          </>
        ) : (
          <>
            <Banner tone="warn">
              {t('현재 파일은 버전 기록에 보관됩니다.', 'The current file will be archived.')}
            </Banner>
            <Row label={t('복구할 버전', 'Restore')}>{timestamp}</Row>
            <Row label={t('보관할 버전', 'Archive')}>{t('현재 파일', 'Current file')}</Row>
          </>
        )}
        {error && <Banner tone="bad">{error}</Banner>}
      </Page>
    )
  }
  return (
    <Page
      title={conflicts ? t('충돌 비교', 'Compare conflict') : v.path}
      subtitle={conflicts ? v.path : timestamp + t(' · 수정 전 내용', ' · Archived contents')}
      actions={
        <>
          {!conflicts && <button onClick={close}>{t('뒤로', 'Back')}</button>}
          {conflicts && (
            <button disabled={!comparison} onClick={() => confirm(false)}>
              {t('보관본 복구', 'Restore archived')}
            </button>
          )}
          <End>
            <button className="primary" disabled={!comparison} onClick={() => confirm(conflicts)}>
              {conflicts ? t('현재본 유지', 'Keep current') : t('복구', 'Restore')}
            </button>
          </End>
        </>
      }
    >
      <FolderPicker view={conflicts ? 'conflicts' : 'history'} />
      {failure ? (
        <Banner tone="bad">{failure}</Banner>
      ) : !comparison ? (
        <output>{t('비교 중…', 'Comparing…')}</output>
      ) : (
        <div className="compare">
          <section>
            <small>{t('현재 버전', 'Current version')}</small>
            <strong>{local}</strong>
            <pre className="ok">
              {comparison.current_text ??
                (comparison.current_size == null
                  ? t('현재 파일 없음', 'Not present')
                  : amount(comparison.current_size))}
            </pre>
          </section>
          <section>
            <small>{t('보관된 버전', 'Archived version')}</small>
            <strong>{timestamp}</strong>
            <pre className="warn">{comparison.archived_text ?? amount(v.size)}</pre>
          </section>
        </div>
      )}
      <small>
        {conflicts
          ? t('유지할 버전을 선택하세요.', 'Select the version to keep.')
          : t('보관된 버전을 현재 파일로 복원할 수 있습니다.', 'You can restore this version.')}
      </small>
    </Page>
  )
}
