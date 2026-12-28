import { useEffect, useState } from 'react'
import { ArrowLeft, ArrowRight, CircleCheck, FileText } from 'lucide-react'
import { engine, call } from '../api'
import { useDesktop } from '../app/workspace'
import { versionKind, type Version } from '../model'
import { Banner, End, FileLine, Page, Row } from '../ui/kit'
import { moment } from '../ui/format'
import { Timeline } from './Timeline'

import { FolderPicker } from './FolderPicker'
export function HistoryView() {
  const { folder, data, route, status, t } = useDesktop()
  const conflicts = route.view === 'conflicts'
  const title = conflicts ? t('충돌', 'Conflicts') : t('버전 기록', 'Version history')
  if (!folder || folder.policy.paused || data.settings.paused)
    return (
      <Page title={title}>
        <FolderPicker view={conflicts ? 'conflicts' : 'history'} />
        <small>
          {folder
            ? t('동기화를 재개하면 기록을 확인할 수 있습니다.', 'Resume sync to see history.')
            : t('등록된 폴더가 없습니다.', 'No folders registered.')}
        </small>
      </Page>
    )
  return (
    <Records
      key={folder.anchor ?? folder.name}
      name={folder.name}
      conflicts={conflicts}
      count={status?.summary.conflicts ?? 0}
    />
  )
}

function Records({ name, conflicts, count }: { name: string; conflicts: boolean; count: number }) {
  const { t, route, prefs, go, run } = useDesktop()
  const [records, load] = useState<Version[]>()
  const [offset, page] = useState(0)
  const [generation, reload] = useState(0)
  const [selected, choose] = useState('')
  const [compare, inspect] = useState<Version>()
  const [message, say] = useState('')
  const [error, fail] = useState('')
  const path = route.path
  useEffect(() => {
    let current = true
    const task = path
      ? engine('file_history', { name, path, offset })
      : engine('history', { name, conflicts, offset })
    task.then(
      (rows) => {
        if (current) load(rows)
      },
      (e) => {
        if (current) fail(String(e))
      },
    )
    return () => {
      current = false
    }
  }, [name, path, conflicts, offset, generation])
  const update = (n: number) => {
    choose('')
    load(undefined)
    page(n)
    fail('')
    reload((v) => v + 1)
  }
  if (compare)
    return (
      <Timeline
        name={name}
        version={compare}
        conflicts={conflicts}
        close={() => inspect(undefined)}
        done={(text) => {
          say(text)
          inspect(undefined)
          update(0)
        }}
      />
    )
  const rows = records?.filter((v) => !conflicts || (v.kind.startsWith('conflict') && !v.resolved))
  const chosen = rows?.find((v) => v.id === selected) ?? rows?.[0]
  const resolved = conflicts && records && count === 0 && !chosen
  const title = conflicts
    ? t('충돌 ', 'Conflicts · ') + count + t('건', '')
    : t('버전 기록', 'Version history')
  return (
    <Page
      title={title}
      subtitle={
        name +
        ' · ' +
        (path ??
          (conflicts ? t('동시 편집', 'Concurrent changes') : t('전체 기록', 'All versions')))
      }
      actions={
        <>
          {offset > 0 && (
            <button
              aria-label={t('이전 페이지', 'Previous page')}
              onClick={() => update(offset - 100)}
            >
              <ArrowLeft />
            </button>
          )}
          {records?.length === 100 && (
            <button aria-label={t('다음 페이지', 'Next page')} onClick={() => update(offset + 100)}>
              <ArrowRight />
            </button>
          )}
          <End>
            {message || resolved ? (
              <button
                className="primary"
                onClick={() =>
                  conflicts
                    ? go('history', { name, inFolder: route.inFolder })
                    : run(() => call('open', { name }))
                }
              >
                {conflicts ? t('버전 기록', 'Version history') : t('폴더 열기', 'Open folder')}
              </button>
            ) : (
              <button
                className="primary"
                disabled={!chosen}
                onClick={() => chosen && inspect(chosen)}
              >
                {t('비교', 'Compare')}
              </button>
            )}
          </End>
        </>
      }
    >
      <FolderPicker view={conflicts ? 'conflicts' : 'history'} />
      {error ? (
        <>
          <Banner tone="bad">{error}</Banner>
          <button onClick={() => update(offset)}>{t('다시 시도', 'Retry')}</button>
        </>
      ) : !records ? (
        <output>{t('기록을 불러오는 중…', 'Loading history…')}</output>
      ) : null}
      {resolved ? (
        <div className="center">
          <CircleCheck size={46} className="ok" />
          <h2>{t('모든 충돌을 해결했습니다', 'All conflicts resolved')}</h2>
          <small>{message}</small>
        </div>
      ) : (
        <>
          {message ? (
            <Banner tone="ok">{message}</Banner>
          ) : conflicts && chosen ? (
            <Banner tone="warn">
              {t('두 기기에서 같은 파일을 수정했습니다.', 'Two devices changed the same file.')}
            </Banner>
          ) : null}
          {records && !chosen && (
            <small>{t('보관된 버전이 없습니다.', 'No archived versions.')}</small>
          )}
          {chosen && (
            <>
              <div className="scroll stack">
                {rows?.map((v) => (
                  <FileLine
                    key={v.id}
                    name={v.path}
                    icon={<FileText />}
                    size={moment(v.time, prefs.ko)}
                    detail={<span className="accent">{versionKind(v.kind, t)}</span>}
                    selected={v.id === chosen.id}
                    onClick={() => {
                      choose(v.id)
                      say('')
                    }}
                  />
                ))}
              </div>
              <hr />
              <Row label={t('선택한 파일', 'Selected file')}>{chosen.path}</Row>
            </>
          )}
        </>
      )}
    </Page>
  )
}
