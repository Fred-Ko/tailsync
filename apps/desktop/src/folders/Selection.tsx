import { useEffect, useState } from 'react'
import { ChevronRight, Folder } from 'lucide-react'
import { call, type DirectoryListing } from '../api'
import type { Folder as SharedFolder } from '../model'
import { useDesktop } from '../app/workspace'
import { useFormAction } from '../useFormAction'
import { Banner, Check, End, FileLine, Page } from '../ui/kit'
import { literalPattern } from './patterns'

type TreeProps = {
  root: string
  under?: string
  ignore: string[]
  change: (list: string[]) => void
}
function Tree({ root, under = '', ignore, change }: TreeProps) {
  const [list, setList] = useState<DirectoryListing>()
  const [expanded, expand] = useState('')
  const [error, fail] = useState('')
  const { t } = useDesktop()
  useEffect(() => {
    let current = true
    call('tree', { root, under }).then(
      (v) => {
        if (current) setList(v)
      },
      (e) => {
        if (current) fail(String(e))
      },
    )
    return () => {
      current = false
    }
  }, [root, under])
  if (error) return <Banner tone="bad">{error}</Banner>
  if (!list) return <small>…</small>
  if (!list.children.length) return <small>{t('하위 폴더가 없습니다.', 'No subfolders.')}</small>
  return (
    <div className="stack">
      {list.children.map((part) => {
        const path = under ? under + '/' + part : part
        const rule = literalPattern(path)
        const included = !ignore.includes(rule)
        return (
          <div key={path} className="stack">
            <div className="row">
              <Check
                checked={included}
                change={(v) => change(v ? ignore.filter((s) => s !== rule) : [...ignore, rule])}
              >
                {part}
              </Check>
              <button
                className="icon"
                aria-label={part + t(' 하위 폴더', ' subfolders')}
                disabled={!included}
                aria-expanded={expanded === path}
                onClick={() => expand(expanded === path ? '' : path)}
              >
                <ChevronRight size={14} />
              </button>
            </div>
            {included && expanded === path && (
              <div className="nested">
                <Tree {...{ root, under: path, ignore, change }} />
              </div>
            )}
          </div>
        )
      })}
    </div>
  )
}
export function Selection({ item }: { item: SharedFolder }) {
  const { go, back, refresh, t } = useDesktop()
  const [patterns, edit] = useState(item.policy.ignore.join('\n'))
  const [review, show] = useState(false)
  const { busy, error, perform } = useFormAction()
  const ignore = patterns.split('\n').filter(Boolean)
  const added = ignore.filter((p) => !item.policy.ignore.includes(p))
  const removed = item.policy.ignore.filter((p) => !ignore.includes(p))
  const save = () =>
    perform(async () => {
      await call('policy', { name: item.name, policy: { ...item.policy, ignore } })
      await refresh()
      go('home', {
        name: item.name,
        message: t('동기화할 폴더를 변경했습니다.', 'Selective sync updated.'),
      })
    })
  return (
    <Page
      title={review ? t('변경 검토', 'Review changes') : t('선택 동기화', 'Selective sync')}
      subtitle={
        review
          ? t('동기화 대상에서 제외할 폴더 또는 규칙 ', 'New exclusions · ') + added.length
          : item.name + t(' / 하위 폴더', ' / Subfolders')
      }
      actions={
        <>
          <button disabled={busy} onClick={() => (review ? show(false) : back())}>
            {review ? t('이전', 'Previous') : t('취소', 'Cancel')}
          </button>
          <End>
            <button
              className="primary"
              disabled={busy || !(added.length || removed.length)}
              onClick={() => (review ? save() : show(true))}
            >
              {review ? t('저장', 'Save') : t('변경 검토', 'Review changes')}
            </button>
          </End>
        </>
      }
    >
      {review ? (
        <>
          <div className="scroll stack">
            {[...new Set([...added, ...removed])].map((p) => (
              <FileLine
                icon={<Folder />}
                key={p}
                name={p}
                detail={added.includes(p) ? t('제외', 'Exclude') : t('다시 포함', 'Include')}
              />
            ))}
          </div>
          <small>
            {t(
              '제외한 경로의 변경 사항은 보내거나 받지 않습니다.',
              'Changes to excluded paths will not sync.',
            )}
          </small>
        </>
      ) : (
        <>
          <div className="scroll stack">
            <Tree root={item.root} ignore={ignore} change={(v) => edit(v.join('\n'))} />
          </div>
          <Banner tone="warn">
            {t('체크를 해제해도 기존 파일은 유지됩니다.', 'Unchecking a folder keeps its files.')}
          </Banner>
          <details>
            <summary>{t('제외 경로 및 glob 패턴', 'Exclude paths and patterns')}</summary>
            <textarea
              aria-label={t('제외 규칙', 'Ignore rules')}
              rows={4}
              value={patterns}
              onChange={(e) => edit(e.target.value)}
            />
          </details>
        </>
      )}
      {error && <Banner tone="bad">{error}</Banner>}
    </Page>
  )
}
