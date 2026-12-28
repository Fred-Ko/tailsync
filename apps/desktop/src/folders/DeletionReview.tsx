import { call } from '../api'
import { useDesktop } from '../app/workspace'
import { confirmAction } from '../confirm'
import type { Folder } from '../model'
import { Banner, Check } from '../ui/kit'
import { useFormAction } from '../useFormAction'

export function DeletionReview({ item }: { item: Folder }) {
  const { t, refresh, status, go, offline } = useDesktop()
  const { busy, error, perform } = useFormAction()
  const { name, anchor, policy } = item
  const enabled = policy.review_deletions
  const pending = status?.summary.review
  const change = (next: boolean) =>
    perform(async () => {
      if (!anchor || enabled === undefined || next === enabled) return
      if (
        !next &&
        !(await confirmAction(
          t,
          [
            name,
            t(
              '이 기기에서 앞으로 이 폴더의 대량 삭제를 검토 없이 보내고 받습니다. 다른 기기의 파일도 삭제될 수 있습니다.',
              'This device will send and receive new bulk deletions for this folder without review. Files on other devices may also be deleted.',
            ),
            t(
              '기존 검토 요청과 의심스러운 대량 덮어쓰기 보호는 유지됩니다. 상대 기기의 검토 설정은 바뀌지 않습니다.',
              'Pending reviews and suspicious overwrite protection remain in place. Other devices keep their own settings.',
            ),
          ].join('\n\n'),
          {
            title: t('대량 삭제 검토를 끌까요?', 'Turn off bulk deletion review?'),
            accept: t('검토 끄기', 'Turn off review'),
          },
        ))
      )
        return
      await call('deletion_review', { name, anchor, enabled: next })
      await refresh()
    })
  return (
    <>
      <div className="between">
        <Check
          checked={enabled ?? true}
          disabled={!anchor || enabled === undefined || offline || busy}
          change={change}
        >
          {t('대량 삭제 검토', 'Review bulk deletions')}
        </Check>
        {pending ? (
          <button className="link warn" onClick={() => go('review', { name })}>
            {t('검토 대기 ', 'Pending ')}
            {pending.count.toLocaleString()}
            {t('건', '')}
          </button>
        ) : (
          <small className={enabled === false ? 'warn' : 'muted'}>
            {enabled === false ? t('자동 반영', 'Automatic') : t('송신·수신', 'Send and receive')}
          </small>
        )}
      </div>
      {enabled === undefined && (
        <small>{t('엔진을 업데이트하고 다시 시작하세요.', 'Update and restart the engine.')}</small>
      )}
      {error && <Banner tone="bad">{error}</Banner>}
    </>
  )
}
