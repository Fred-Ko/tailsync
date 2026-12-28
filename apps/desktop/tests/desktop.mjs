import assert from 'node:assert/strict'
import { test } from 'node:test'
import { focusNext, desktop, fixture, button, folder, waitForPending } from './fixture.mjs'
import './flows.mjs'
import './language.mjs'
import './updates.mjs'

test('시작 화면과 정보 화면은 번들에 포함된 앱 아이콘을 표시한다', async (t) => {
  const page = await desktop(t, { offline: true })
  const favicon = await page.locator('link[rel="icon"]').evaluate((link) => link.href)
  const iconSource = () =>
    page.locator('img.app-icon').evaluate(async (image) => {
      await image.decode()
      return image.currentSrc
    })
  await button(page, '다시 시작').waitFor()
  assert.equal(await iconSource(), favicon)
  await page.evaluate(() => {
    window.testApp.offline = false
  })
  await button(page, '다시 시작').click()
  await folder(page, '자료').waitFor()
  await page.keyboard.press('Control+,')
  await button(page.locator('.sidebar'), '정보').click()
  assert.equal(await iconSource(), favicon)
})

test('엔진 시작 오류에서 재시도하고 한글 조합 중에는 단축키를 무시한다', async (t) => {
  const page = await desktop(t, { offline: true })
  await page.getByText('시험 엔진 연결 실패').waitFor()
  await page.evaluate(() => {
    window.testApp.offline = false
  })
  await button(page, '다시 시작').click()
  await folder(page, '자료').waitFor()
  await page.evaluate(() =>
    window.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'n', ctrlKey: true, isComposing: true }),
    ),
  )
  assert.equal(await page.getByRole('heading', { name: '폴더 추가' }).count(), 0)
  await page.keyboard.press('Control+n')
  await page.getByRole('heading', { name: '폴더 추가' }).waitFor()
  assert.equal(await page.evaluate(() => document.activeElement.textContent), '폴더 선택')
  await page.keyboard.press('Escape')
  await page.getByRole('heading', { name: '폴더 추가' }).waitFor({ state: 'hidden' })
  await page.setViewportSize({ width: 410, height: 420 })
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true)
})

test('지연된 기록·비교 응답은 폴더 전환 후 현재 표시를 바꾸지 않는다', async (t) => {
  const page = await desktop(t)
  await button(page, 'TailSync 메뉴').click()
  await button(page, '버전 기록').click()
  await waitForPending(page, 1)
  const picker = page.getByRole('combobox', { name: '공유' })
  await picker.selectOption('사진')
  await waitForPending(page, 2)
  await page.evaluate(() =>
    window.testApp.pending[1].resolve([
      { id: 'one', path: '현재 사진', time: 1, size: 3, kind: 'replace', hash: '123' },
    ]),
  )
  await page.getByText('현재 사진').first().waitFor()
  await button(page, '비교').click()
  await waitForPending(page, 3)
  await picker.selectOption('자료')
  await waitForPending(page, 4)
  await page.evaluate(() => {
    window.testApp.pending[3].resolve([
      { id: 'one', path: '현재 자료', time: 2, size: 2, kind: 'replace', hash: '321' },
    ])
    window.testApp.pending[2].resolve({ archived_text: '이전 폴더의 비교 내용' })
    window.testApp.pending[0].reject(new Error('이전 요청 오류'))
  })
  await page.getByText('현재 자료').first().waitFor()
  await button(page, '비교').click()
  await waitForPending(page, 5)
  await page.evaluate(() => window.testApp.pending[4].resolve({ archived_text: '선택한 자료' }))
  await page.getByText('선택한 자료').waitFor()
  assert.doesNotMatch(await page.locator('body').innerText(), /이전 폴더|이전 요청 오류|현재 사진/)
  await button(page, '복구').click()
  await button(page, '취소').click()
  assert.equal(
    await page.evaluate(() => window.testApp.requests.some((r) => r.action?.op === 'restore')),
    false,
  )
})

test('공유 대상의 포트를 변경하면 지문 확인을 다시 요구한다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').click()
  const dialog = page.getByRole('main')
  await button(dialog, '기기 공유').click()
  await dialog.getByRole('combobox').selectOption('studio')
  await button(dialog, '상대 지문 조회').click()
  await dialog.getByRole('checkbox').check()
  const send = button(dialog, '공유 요청 보내기')
  assert.equal(await send.isEnabled(), true)
  await button(dialog, '취소').click()
  await dialog.getByRole('spinbutton').fill('8445')
  await button(dialog, '상대 지문 조회').click()
  assert.equal(await send.isDisabled(), true)
  await button(dialog, '취소').click()
  assert.equal(await dialog.getByRole('checkbox').count(), 0)
  await button(dialog, '취소').click()
  await button(dialog, '선택 동기화').click()
  await dialog.getByRole('checkbox').uncheck()
  await dialog.locator('summary').click()
  const list = dialog.getByRole('textbox')
  const defaults = fixture.requests.policy.policy.ignore
  assert.equal(await list.inputValue(), [...defaults, '\\[보존\\]\\*'].join('\n'))
  await dialog.getByRole('checkbox').check()
  assert.equal(await list.inputValue(), defaults.join('\n'))
})

test('진행 중인 폴더에서 전송 화면으로 이동하고 트레이 오류를 표시한다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').waitFor()
  await page.evaluate(() => {
    window.testApp.snapshot.settings.folders[0].peers = [
      { id: 'studio', name: '시험 기기', port: 7445 },
    ]
    Object.assign(window.testApp.snapshot.states[0], { active: 1, completed: 517, reused: 2097152 })
    window.testApp.emit('share-arrived')
  })
  await page.getByText(/항목 517개 처리/).waitFor()
  await button(page, '전송 현황').last().focus()
  await page.keyboard.press('Enter')
  await page.getByText('재사용한 용량').waitFor()
  await page.getByText('2.1 MB').waitFor()
  await button(page, '뒤로').click()
  await page.evaluate(() => window.testApp.emit('tray-error'))
  await page
    .getByRole('alert')
    .getByText(/트레이 명령/)
    .waitFor()
})

test('정책과 공유 대상의 저장이 실패하면 편집 내용을 유지해 한 번에 다시 보낸다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').click()
  const dialog = page.getByRole('main')
  await button(dialog, '폴더 설정').click()
  await button(dialog, '기본 정보').click()
  await dialog.getByRole('checkbox', { name: '동기화 사용' }).uncheck()
  await button(dialog, '기기 공유').click()
  await dialog.getByRole('combobox').selectOption('studio')
  const port = dialog.getByRole('spinbutton')
  const probe = button(dialog, '상대 지문 조회')
  await port.fill('7445.5')
  assert.equal(await probe.isDisabled(), true)
  await port.fill('7446')
  await probe.click()
  await dialog.getByRole('checkbox').check()
  const submit = button(dialog, '공유 요청 보내기')
  await page.evaluate(() => {
    window.testApp.pairError = '시험 저장 실패'
  })
  await submit.click()
  await dialog.getByRole('alert').getByText('시험 저장 실패').waitFor()
  assert.equal(
    await page.evaluate(() => window.testApp.requests.find((r) => r.type === 'pair').port),
    7446,
  )
  assert.equal(await dialog.getByRole('checkbox').isChecked(), true)
  await page.evaluate(() => {
    window.testApp.pairError = undefined
  })
  await submit.click()
  await dialog.getByText('승인 대기 중').waitFor()
  const changes = await page.evaluate(() =>
    window.testApp.requests.filter((request) => ['policy', 'pair'].includes(request.type)),
  )
  const expected = {
    type: 'pair',
    name: '자료',
    id: 'studio',
    port: 7446,
    fingerprint: 'a'.repeat(64),
    policy: { ...fixture.requests.policy.policy, paused: true },
  }
  assert.deepEqual(changes, [expected, expected])
})

test('최소 창 너비에서 키보드로 탭과 폴더 편집기를 사용할 수 있다', async (t) => {
  const page = await desktop(t)
  await page.setViewportSize({ width: 410, height: 420 })
  await button(page, '사이드바').focus()
  await page.keyboard.press('Enter')
  await folder(page, '자료').focus()
  await page.keyboard.press('Enter')
  await button(page, '개요').waitFor()
  await button(page, '개요').focus()
  await page.keyboard.press(focusNext)
  await page.keyboard.press('Enter')
  assert.equal(await button(page, '파일 탐색기').getAttribute('aria-current'), 'page')
  const tabs = page.locator('.detailTabs')
  assert.equal(await tabs.evaluate((el) => el.scrollWidth <= el.clientWidth), true)
  await page.keyboard.press('Control+1')
  const add = page.getByTitle('폴더 추가')
  await add.focus()
  await page.keyboard.press('Enter')
  await page.getByText('폴더 선택', { exact: true }).waitFor()
  await page.keyboard.press('Escape')
  assert.equal(await add.evaluate((el) => el === document.activeElement), true)
})

test('저장소가 차단돼도 화면을 열고 현재 세션에 설정 변경을 적용한다', async (t) => {
  const page = await desktop(t, { storageBlocked: true })
  await folder(page, '자료').waitFor()
  await page.keyboard.press('Control+,')
  const theme = page.getByRole('combobox', { name: '화면 테마' })
  await theme.selectOption('light')
  await button(page, '적용').click()
  await page
    .getByRole('alert')
    .getByText(/이번 실행에만 적용/)
    .waitFor()
  await page.waitForFunction(() => document.documentElement.dataset.theme === 'light')
  assert.equal(await theme.inputValue(), 'light')
  assert.equal(await button(page, '적용').count(), 0)
  await button(page, '뒤로').click()
  await folder(page, '자료').waitFor()
})

test('공유 요청을 바꾸면 지문 확인을 초기화하고 승인한 폴더만 전달한다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').waitFor()
  await page.evaluate(() => {
    const { settings } = window.testApp.snapshot
    settings.inbox = settings.folders.map((folder, index) => {
      folder.anchor = 'anchor-' + index
      return {
        id: 'request-' + index,
        share: folder.name,
        mode: 'two-way',
        fingerprint: String(index).repeat(64),
        device: { id: 'device-' + index, name: '보낸 기기 ' + index, port: 7445 },
        received_at: 1,
      }
    })
    window.testApp.emit('share-inbox')
  })
  const select = page.getByRole('combobox', { name: /받은 공유 요청/ })
  const trust = page.getByRole('checkbox', { name: /인증서 지문/ })
  const review = async () => {
    await button(page, '요청 검토').click()
    await button(page, '다음').click()
  }
  await review()
  const approve = button(page, '공유 승인')
  await trust.check()
  assert.equal(await approve.isEnabled(), true)
  await button(page, '이전').click()
  await button(page, '이전').click()
  await select.selectOption('request-1')
  await review()
  assert.equal(await trust.isChecked(), false)
  assert.equal(await approve.isDisabled(), true)
  await trust.check()
  await page.getByText('/test/사진').waitFor()
  await button(page, '이전').click()
  await button(page, '다음').click()
  const accepted = () =>
    page.evaluate(() =>
      window.testApp.requests.filter((request) => request.action?.op === 'accept_share'),
    )
  assert.deepEqual(await accepted(), [])
  await approve.click()
  await page.getByText('공유 요청을 승인했습니다.').waitFor()
  assert.deepEqual(await accepted(), [
    {
      type: 'engine',
      action: {
        op: 'accept_share',
        id: 'request-1',
        fingerprint: '1'.repeat(64),
        mode: 'two-way',
        existing: 'anchor-1',
        path: null,
      },
    },
  ])
})

test('본문 전송이 없는 5GB 복사에서도 진행률을 갱신하고 완료 상태를 유지한다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').waitFor()
  await page.keyboard.press('Control+t')
  await page.locator('main progress').waitFor()
  for (const done of [25, 250, 1250, 2475, 2500]) {
    await page.evaluate((n) => {
      const state = window.testApp.snapshot.states[0]
      state.sent = 0
      state.received = 0
      state.reused = n * 2_000_000
      state.summary.pending = 2500 - n
      state.active = n < 2500 ? 1 : 0
      state.completed = state.active ? n : 0
      if (!state.active) {
        state.last_transfer = {
          peer: 'studio',
          send: false,
          completed: n,
          payload: 0,
          reused: state.reused,
          resumed: 0,
          time: 1,
        }
      }
      window.testApp.emit('share-arrived')
    }, done)
    await page.waitForFunction(
      (percent) => document.querySelector('main progress')?.value === percent,
      (done / 2500) * 100,
    )
  }
  const transfer = page.getByRole('main')
  await transfer.getByText('동기화 완료', { exact: true }).waitFor()
  await transfer.getByText('5 GB', { exact: true }).waitFor()
  await transfer.getByText('0 B', { exact: true }).waitFor()
  assert.match(await transfer.innerText(), /2,500개 항목/)
})
