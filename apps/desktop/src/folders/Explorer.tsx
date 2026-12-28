import { useEffect, useRef, useState } from 'react'
import {
  ArrowUp,
  ChevronLeft,
  ChevronRight,
  Ellipsis,
  FileCode,
  FileText,
  Search,
} from 'lucide-react'
import { call, type BrowseCursor, type DirectoryPage } from '../api'
import { useDesktop } from '../app/workspace'
import type { Folder, Status } from '../model'
import { amount, relativeTime, moment } from '../ui/format'
import { Banner, FolderIcon } from '../ui/kit'
import { FileInfo, resolveStatus } from './FileInfo'

type BrowserProps = { item: Folder; state: Status; under: string; change: (path: string) => void }
export function Explorer({ item, state, under, change }: BrowserProps) {
  const { t, route, data, prefs, go, searchBox } = useDesktop()
  const [now, updateNow] = useState(() => Date.now())
  useEffect(() => {
    const timer = setInterval(() => updateNow(Date.now()), 60000)
    return () => clearInterval(timer)
  }, [])
  const [query, search] = useState('')
  const [filter, setFilter] = useState('')
  const [pages, setPages] = useState<BrowseCursor[]>([])
  const [selected, select] = useState('')
  const [panel, showPanel] = useState(false)
  const list = useRef<HTMLDivElement>(null)
  const opener = useRef<HTMLElement | null>(null)
  const choose = (name: string) => {
    if (document.activeElement instanceof HTMLElement) opener.current = document.activeElement
    select(name)
    showPanel(true)
  }
  const close = () => {
    showPanel(false)
    if (opener.current?.isConnected) opener.current.focus({ preventScroll: true })
  }
  useEffect(() => {
    if (route.focusSearch) searchBox.current?.focus()
    const narrow = matchMedia('(max-width:1150px)')
    const fold = () => {
      if (narrow.matches) showPanel(false)
    }
    narrow.addEventListener('change', fold)
    return () => narrow.removeEventListener('change', fold)
  }, [route.focusSearch, searchBox])
  useEffect(() => {
    if (!panel) return
    const key = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.isComposing || document.querySelector('dialog[open]'))
        return
      event.preventDefault()
      close()
    }
    window.addEventListener('keydown', key, true)
    return () => window.removeEventListener('keydown', key, true)
  }, [panel])
  const [page, setPage] = useState<DirectoryPage>()
  const [error, fail] = useState('')
  const [version, refresh] = useState(0)
  const [descending, reverse] = useState(false)
  const parts = under ? under.split('/') : []
  const name = item.name
  const after = pages.at(-1) ?? null
  const move = (path: string) => {
    change(path)
    select('')
    setPage(undefined)
    setPages([])
    search('')
    setFilter('')
  }
  useEffect(() => {
    if (query.trim() === filter) return
    const timer = setTimeout(() => {
      setPage(undefined)
      setFilter(query.trim())
      setPages([])
      select('')
    }, 180)
    return () => clearTimeout(timer)
  }, [query, filter])
  useEffect(() => {
    let active = true
    call('browse', { name, under, query: filter, after, descending }).then(
      (v) => {
        if (active) {
          setPage(v)
          fail('')
        }
      },
      (e) => {
        if (active) {
          fail(String(e))
          setPage(undefined)
        }
      },
    )
    return () => {
      active = false
    }
  }, [name, under, after, filter, version, descending])
  // 연속 반영 중에는 목록을 반복 순회하지 않고 상태 스냅샷으로 진행률만 갱신한다.
  const revision = state.summary.revision
  const pending = state.summary.pending
  const last = useRef({ revision, pending })
  useEffect(() => {
    if (
      state.active ||
      state.scanning ||
      (last.current.revision === revision && last.current.pending === pending)
    )
      return
    const timer = setTimeout(() => {
      last.current = { revision, pending }
      refresh((value) => value + 1)
    }, 250)
    return () => clearTimeout(timer)
  }, [revision, pending, state.active, state.scanning])
  const entries = page?.items ?? []
  const picked = entries.find((e) => e.name === selected)
  const path = (leaf: string) => (under ? under + '/' + leaf : leaf)
  return (
    <div className={'explorer' + (picked && panel ? ' inspecting' : '')}>
      <section className="catalog">
        <div className="breadcrumbs">
          <button
            className="icon"
            title={t('상위 폴더', 'Parent folder')}
            disabled={!under}
            onClick={() => move(parts.slice(0, -1).join('/'))}
          >
            <ChevronLeft />
          </button>
          <div className="crumbs">
            <FolderIcon size={20} />
            {[name, ...parts].map((part, i) => (
              <span className="row" key={i}>
                {i > 0 && <ChevronRight />}
                <button
                  className="link"
                  title={part}
                  onClick={() => move(parts.slice(0, i).join('/'))}
                >
                  {part}
                </button>
              </span>
            ))}
          </div>
          <label className="search">
            <Search size={15} />
            <input
              type="search"
              placeholder={t('폴더 내 검색', 'Search folder')}
              aria-label={t('폴더 내 검색', 'Search folder')}
              value={query}
              ref={searchBox}
              onChange={(e) => search(e.target.value)}
            />
          </label>
        </div>
        <div className="fileGrid headers">
          <button
            className="link"
            onClick={() => {
              reverse(!descending)
              setPage(undefined)
              setPages([])
              select('')
            }}
          >
            {t('이름', 'Name')}
            <ArrowUp className={descending ? 'rotated' : ''} />
          </button>
          <span>{t('크기', 'Size')}</span>
          <span>{t('동기화 상태', 'Sync status')}</span>
          <span>{t('수정 시간', 'Modified')}</span>
        </div>
        <div className="scroll grow" ref={list}>
          {error ? (
            <>
              <Banner tone="bad">{error}</Banner>
              <button onClick={() => refresh((v) => v + 1)}>{t('다시 시도', 'Retry')}</button>
            </>
          ) : !page ? (
            <small>…</small>
          ) : !entries.length ? (
            <small>{t('표시할 항목이 없습니다.', 'No items.')}</small>
          ) : null}
          {entries.map((entry, index) => {
            const File = /\.(tsx?|jsx?|css|html|rs|py)$/i.test(entry.name) ? FileCode : FileText
            const { label, tone, Icon } = resolveStatus(
              entry,
              state,
              path(entry.name),
              t,
              data.settings.paused || item.policy.paused,
            )
            return (
              <div
                key={entry.name}
                className={'fileGrid fileEntry' + (picked === entry ? ' chosen' : '')}
              >
                <button
                  className="fileName"
                  aria-pressed={selected === entry.name}
                  onKeyDown={(event) => {
                    if (event.nativeEvent.isComposing || event.keyCode === 229) {
                      if (event.key === 'Enter') event.preventDefault()
                      return
                    }
                    if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return
                    event.preventDefault()
                    const next = index + (event.key === 'ArrowDown' ? 1 : -1)
                    const row = entries[next]
                    if (row) {
                      list.current?.querySelectorAll<HTMLButtonElement>('.fileName')[next]?.focus()
                      select(row.name)
                      if (panel) choose(row.name)
                    }
                  }}
                  onClick={() => (entry.directory ? move(path(entry.name)) : choose(entry.name))}
                  title={entry.name}
                >
                  {entry.directory ? <FolderIcon size={24} /> : <File />}
                  <span className="cut">{entry.name}</span>
                </button>
                <small className="mono">{entry.size === null ? '—' : amount(entry.size)}</small>
                <button className={'link fileState ' + tone} onClick={() => choose(entry.name)}>
                  <Icon />
                  {label}
                </button>
                <small
                  className="cut"
                  title={entry.modified ? moment(entry.modified, prefs.ko) : undefined}
                >
                  {entry.modified ? relativeTime(entry.modified, prefs.ko, now) : '—'}
                </small>
                <button
                  className="icon"
                  aria-label={entry.name + t(' 정보', ' info')}
                  onClick={() => choose(entry.name)}
                >
                  <Ellipsis />
                </button>
              </div>
            )
          })}
        </div>
        {page && (
          <div className="pageCount">
            <small>
              {t('폴더 ', 'Folders ') +
                page.folders +
                t('개 · 파일 ', ' · Files ') +
                page.files +
                t('개', '')}
            </small>
            <span className="grow" />
            {pages.length > 0 && (
              <button
                className="link"
                onClick={() => {
                  setPage(undefined)
                  select('')
                  setPages((p) => p.slice(0, -1))
                }}
              >
                {t('이전', 'Previous')}
              </button>
            )}
            {page.next && (
              <button
                className="link"
                onClick={() => {
                  const next = page.next
                  if (next) {
                    setPage(undefined)
                    select('')
                    setPages((p) => [...p, next])
                  }
                }}
              >
                {t('다음', 'Next')}
              </button>
            )}
            {state.summary.conflicts > 0 && (
              <button
                className="link bad"
                onClick={() => go('conflicts', { name, inFolder: true })}
              >
                {t('충돌 ', 'Conflicts ') + state.summary.conflicts}
              </button>
            )}
          </div>
        )}
      </section>
      {picked && panel && (
        <FileInfo
          key={path(picked.name)}
          {...{ item, state, entry: picked, under }}
          path={path(picked.name)}
          close={close}
          changed={() => refresh((v) => v + 1)}
        />
      )}
    </div>
  )
}
