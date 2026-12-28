import { useLayoutEffect, useRef, useState } from 'react'
import { FileText } from 'lucide-react'
import { engine } from '../api'
import { useDesktop } from '../app/workspace'
import { Banner, Check, End, FileLine, Page, Row } from '../ui/kit'
import { amount } from '../ui/format'
import { useFormAction } from '../useFormAction'
import type { Review as ReviewData } from '../model'
import { englishCount } from '../language'
import { FolderPicker } from './FolderPicker'

export function Review() {
  const { status, t, route, go, folder } = useDesktop()
  const current = status?.summary.review
  return current && folder ? (
    <Decision key={current.token} review={current} name={folder.name} />
  ) : (
    <Page
      title={
        route.message ? t('삭제 검토 완료', 'Review completed') : t('삭제 검토', 'Deletion review')
      }
      subtitle={folder?.name}
      actions={
        <End>
          <button className="primary" onClick={() => go('history', { name: folder?.name })}>
            {t('버전 기록', 'Version history')}
          </button>
        </End>
      }
    >
      <FolderPicker view="review" />
      {route.message ? (
        <Banner tone="ok">{route.message}</Banner>
      ) : (
        <small>{t('보류된 변경이 없습니다.', 'No pending review.')}</small>
      )}
      <small>
        {t(
          '보관된 파일은 버전 기록에서 확인할 수 있습니다.',
          'Archived files remain in version history.',
        )}
      </small>
    </Page>
  )
}

function Decision({ review: r, name }: { review: ReviewData; name: string }) {
  const { t, back, refresh, go } = useDesktop()
  const [step, show] = useState<'info' | 'list' | 'confirm'>('info')
  const cancel = useRef<HTMLButtonElement>(null)
  useLayoutEffect(() => {
    if (step === 'confirm') cancel.current?.focus()
  }, [step])
  const [checked, check] = useState(false)
  const { busy, error, perform } = useFormAction()
  const incoming = r.reason === 'incoming-delete'
  const deletion = incoming || r.reason === 'deletion'
  const source =
    r.device ?? (incoming ? t('상대 기기', 'Remote device') : t('이 기기', 'This device'))
  const count = r.count.toLocaleString()
  const items = t(`${count}개`, englishCount(r.count, 'item'))
  const changes = englishCount(r.count, 'change')
  const subject = deletion
    ? t('삭제', 'Deletion')
    : r.reason === 'recovery'
      ? t('복구', 'Recovery')
      : t('대량 덮어쓰기', 'Bulk overwrite')
  const approve = () =>
    perform(async () => {
      if (!checked || step !== 'confirm') return
      await engine('approve', { name, token: r.token })
      await refresh()
      go(
        'review',
        { name, message: t(`${count}개 항목의 변경을 승인했습니다.`, `Approved ${changes}.`) },
        true,
      )
    })
  if (step === 'info')
    return (
      <Page
        title={deletion ? t('삭제 보호', 'Deletion protection') : subject}
        subtitle={name + ' · ' + source}
        actions={
          <End>
            <button className="primary" onClick={() => show('list')}>
              {t('목록 검토', 'Review list')}
            </button>
          </End>
        }
      >
        <FolderPicker view="review" />
        <Banner tone="warn">
          {t(`파일 ${count}개의 변경을 보류했습니다.`, `${changes} on hold.`)}
        </Banner>
        <Row label={t('영향받는 폴더', 'Affected folder')}>{name}</Row>
        <Row label={subject}>{items}</Row>
        <small>
          {incoming
            ? t(
                '승인하기 전에는 이 기기의 파일을 삭제하지 않습니다.',
                'No local files will be removed before approval.',
              )
            : t(
                '승인하기 전에는 변경 사항을 전파하지 않습니다.',
                'Changes are held until approval.',
              )}
        </small>
      </Page>
    )
  if (step === 'list')
    return (
      <Page
        title={subject + t(' ', ' · ') + items}
        subtitle={name + ' · ' + source}
        actions={
          <>
            <button onClick={back}>{t('보류', 'Keep on hold')}</button>
            <End>
              <button disabled={!checked} className="primary" onClick={() => show('confirm')}>
                {t('검토 후 승인', 'Review and approve')}
              </button>
            </End>
          </>
        }
      >
        <div className="scroll stack">
          {r.sample.map((path, i) => (
            <FileLine
              icon={<FileText />}
              key={path}
              name={path}
              size={r.sizes?.[i] != null ? amount(r.sizes[i]) : ''}
            />
          ))}
        </div>
        {r.count > r.sample.length && (
          <small>
            {t('외 ', 'Additional items · ') +
              (r.count - r.sample.length).toLocaleString() +
              t('개', '')}
          </small>
        )}
        <Check checked={checked} change={check}>
          {t('요청 기기와 변경 대상을 확인했습니다.', 'I verified the device and affected files.')}
        </Check>
      </Page>
    )
  return (
    <Page
      title={
        incoming
          ? t(`${count}개 파일을 삭제할까요?`, `Delete ${englishCount(r.count, 'file')}?`)
          : t('변경 사항을 전파할까요?', 'Propagate these changes?')
      }
      subtitle={name}
      actions={
        <>
          <button ref={cancel} disabled={busy} onClick={() => show('list')}>
            {t('취소', 'Cancel')}
          </button>
          <End>
            <button className="destructive" disabled={busy} onClick={approve}>
              {deletion ? t('삭제 승인', 'Approve deletion') : t('변경 승인', 'Approve changes')}
            </button>
          </End>
        </>
      }
    >
      <Banner tone="warn">
        {t('목록이 변경되면 다시 검토해야 합니다.', 'Review again if the list changes.')}
      </Banner>
      <Row label={t('요청 기기', 'Device')}>{source}</Row>
      <Row label={t('변경 대상', 'Affected')}>{t('파일 ', 'Files · ') + count + t('개', '')}</Row>
      {error && <Banner tone="bad">{error}</Banner>}
    </Page>
  )
}
