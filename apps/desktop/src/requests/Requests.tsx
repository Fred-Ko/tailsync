import { useState } from 'react'
import { CircleCheck, Inbox } from 'lucide-react'
import { useDesktop } from '../app/workspace'
import { End, Page } from '../ui/kit'
import { RequestDetails } from './RequestDetails'

export function Requests() {
  const { data, go, t, refresh } = useDesktop()
  const [id, select] = useState('')
  const [declined, setDeclined] = useState(false)
  const requests = data.settings.inbox ?? []
  const current = requests.find((r) => r.id === id) ?? requests[0]
  if (!current || declined)
    return (
      <Page
        title={t('받은 공유 요청', 'Incoming requests')}
        subtitle={t('대기 중인 요청 ', 'Pending · ') + requests.length + t('건', '')}
        actions={
          <End>
            <button className="primary" onClick={() => (current ? setDeclined(false) : go('home'))}>
              {t('완료', 'Done')}
            </button>
          </End>
        }
      >
        <div className="center">
          {declined ? <CircleCheck className="ok" size={46} /> : <Inbox size={46} />}
          <h2>
            {declined
              ? t('요청을 거절했습니다', 'Request declined')
              : t('받은 공유 요청이 없습니다.', 'No incoming requests.')}
          </h2>
          <small>
            {declined
              ? t(
                  '이 기기의 폴더와 파일은 변경되지 않았습니다.',
                  'No local files or folders were changed.',
                )
              : t('다른 기기의 공유 요청이 여기에 표시됩니다.', 'Incoming requests appear here.')}
          </small>
        </div>
      </Page>
    )
  const existing = data.settings.folders.find((f) => f.name === current.share)
  return (
    <RequestDetails
      key={JSON.stringify([
        current.id,
        current.fingerprint,
        existing?.anchor,
        existing?.policy.mode,
      ])}
      {...{ existing, t, requests, select }}
      request={current}
      done={async (accepted) => {
        if (!accepted) setDeclined(true)
        await refresh()
        if (accepted)
          go(
            'traffic',
            {
              name: current.share,
              message: t('공유 요청을 승인했습니다.', 'Folder request accepted.'),
            },
            true,
          )
      }}
    />
  )
}
