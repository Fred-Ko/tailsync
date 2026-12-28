import assert from 'node:assert/strict'
import { test } from 'node:test'
import { desktop, button, folder, waitForPending } from './fixture.mjs'

const sent = (page, name) =>
  page.evaluate(
    (name) => window.testApp.requests.filter((r) => (r.action?.op ?? r.type) === name),
    name,
  )
const heading = (page, name) => page.getByRole('heading', { name, exact: true }).waitFor()

test('첫 폴더는 확인 화면에서 등록하기 전까지 쓰지 않는다', async (t) => {
  const page = await desktop(t, { empty: true })
  await heading(page, '첫 폴더를 추가하세요')
  const main = page.getByRole('main')
  await button(main, '폴더 추가').click()
  await main.locator('.input').click()
  assert.equal(await main.getByRole('textbox').inputValue(), 'Projects')
  await button(main, '다음').click()
  await heading(page, '폴더 등록 확인')
  assert.deepEqual(await sent(page, 'add'), [])
  await button(main, '이전').click()
  await main.getByRole('textbox').fill('공유 자료')
  await button(main, '다음').click()
  await button(main, '등록').click()
  await page.getByText('폴더를 등록했습니다.').waitFor()
  const requests = await sent(page, 'add')
  assert.equal(requests.length, 1)
  assert.equal(requests[0].name, '공유 자료')
  assert.equal(requests[0].pairing, null)
})

test('탐색기에서 하위 폴더를 검색하고 파일 대기 상태와 경로별 기록을 연다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').waitFor()
  await page.evaluate(() => {
    window.testApp.snapshot.states[0].queued = [
      { peer: 'studio', path: 'src/Header.tsx', send: false, total: 8192, done: 0 },
    ]
    window.testApp.snapshot.settings.folders[0].peers = [
      { id: 'studio', name: '시험 기기', port: 7445 },
    ]
    window.testApp.emit('share-arrived')
  })
  await page.setViewportSize({ width: 1232, height: 816 })
  await page.keyboard.press('Control+f')
  await button(page, 'src').click()
  await button(page, 'Button.tsx').waitFor()
  await page.getByRole('searchbox').fill('HEADER')
  await button(page, 'Button.tsx').waitFor({ state: 'hidden' })
  await button(page, 'Header.tsx').click()
  const inspector = page.getByRole('complementary')
  await inspector.getByText('수신 대기').waitFor()
  await button(inspector, '폴더에서 보기').click()
  assert.deepEqual(await sent(page, 'show_directory'), [
    { type: 'show_directory', name: '자료', under: 'src' },
  ])
  await button(inspector, '변경 기록').click()
  await waitForPending(page, 1)
  assert.equal((await sent(page, 'file_history'))[0].action.path, 'src/Header.tsx')
})

test('검토 대상이 바뀌면 이전 삭제 확인을 폐기한다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').waitFor()
  const change = (token) =>
    page.evaluate((token) => {
      window.testApp.snapshot.states[0].summary.review = {
        token,
        count: 124,
        sample: ['file.txt'],
        sizes: [1024],
        reason: 'incoming-delete',
        device: 'fedora',
      }
      window.testApp.emit('share-arrived')
    }, token)
  await change('old')
  for (const token of ['old', 'new']) {
    await button(page, '목록 검토').click()
    if (token === 'old') await button(page, '목록 검토').click()
    const approve = button(page, '검토 후 승인')
    assert.equal(await approve.isDisabled(), true)
    await page.getByRole('checkbox').check()
    await approve.click()
    await button(page, '삭제 승인').waitFor()
    assert.equal(await page.evaluate(() => document.activeElement.textContent), '취소')
    if (token === 'old') {
      await change('new')
      await heading(page, '삭제 보호')
      assert.deepEqual(await sent(page, 'approve'), [])
    } else {
      await button(page, '삭제 승인').click()
      await heading(page, '삭제 검토 완료')
      assert.deepEqual(
        (await sent(page, 'approve')).map((r) => r.action.token),
        ['new'],
      )
    }
  }
})

test('충돌 비교 후 현재본 유지와 보관본 복구를 구분한다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').waitFor()
  await page.evaluate(() => {
    window.testApp.snapshot.states[0].summary.conflicts = 1
    window.testApp.emit('share-arrived')
  })
  await button(page, '충돌 보기').click()
  await waitForPending(page, 1)
  await page.evaluate(() =>
    window.testApp.pending[0].resolve([
      { path: 'notes.txt', id: 'v1', time: 1, size: 6, kind: 'conflict-edit', resolved: false },
    ]),
  )
  await button(page, '비교').click()
  await waitForPending(page, 2)
  await page.evaluate(() =>
    window.testApp.pending[1].resolve({ current_text: '오늘', archived_text: '어제' }),
  )
  await button(page, '현재본 유지').click()
  await button(page, '취소').click()
  assert.deepEqual(await sent(page, 'restore'), [])
  await button(page, '현재본 유지').click()
  await button(page, '확인').click()
  await waitForPending(page, 3)
  await page.evaluate(() => window.testApp.pending[2].resolve([]))
  await heading(page, '모든 충돌을 해결했습니다')
  assert.deepEqual((await sent(page, 'restore'))[0].action, {
    op: 'restore',
    name: '자료',
    id: 'v1',
    keep: true,
  })
})

test('일반 설정에서 바로 테마를 미리 보고 취소하거나 저장한다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').waitFor()
  const theme = async (value) =>
    page.waitForFunction((value) => document.documentElement.dataset.theme === value, value)
  const picker = page.getByRole('combobox', { name: '화면 테마' })
  const apply = button(page, '적용')
  const cancel = button(page, '취소')
  const saved = () => page.evaluate(() => localStorage.getItem('theme'))
  const focused = () => picker.evaluate((el) => el === document.activeElement)
  await page.keyboard.press('Control+,')
  await heading(page, '일반 설정')
  assert.equal(await button(page, '테마 선택').count(), 0)
  assert.equal(await apply.count(), 0)
  assert.equal(await cancel.count(), 0)
  await picker.selectOption('slate')
  await theme('slate')
  await heading(page, '일반 설정')
  assert.equal(await saved(), null)
  await cancel.click()
  await theme('dark')
  assert.equal(await picker.inputValue(), 'dark')
  assert.ok(await focused())
  assert.equal(await saved(), null)
  await picker.selectOption('light')
  await apply.click()
  await theme('light')
  assert.equal(await saved(), 'light')
  assert.equal(await apply.count(), 0)
  assert.equal(await button(page, '완료').count(), 0)
  assert.ok(await focused())
  await picker.selectOption('dark')
  await picker.press('Escape')
  await theme('light')
  await heading(page, '일반 설정')
  await picker.selectOption('slate')
  await picker.selectOption('light')
  assert.equal(await cancel.count(), 0)
  await picker.selectOption('dark')
  await button(page, '뒤로').click()
  await folder(page, '자료').waitFor()
  await theme('light')
  await page.reload()
  await folder(page, '자료').waitFor()
  await theme('light')
})

test('영어 설정에서 시스템 테마를 저장하고 운영체제의 색상 변경을 따른다', async (t) => {
  const page = await desktop(t, { locale: 'en-US', empty: true })
  await page.setViewportSize({ width: 410, height: 420 })
  await page.emulateMedia({ colorScheme: 'light' })
  await button(page, 'Settings').click()
  await heading(page, 'General settings')
  assert.equal(await button(page, 'Choose theme').count(), 0)
  const picker = page.getByRole('combobox', { name: 'Appearance' })
  await picker.selectOption('system')
  await page.waitForFunction(() => document.documentElement.dataset.theme === 'light')
  assert.ok(await page.getByRole('main').evaluate((el) => el.scrollWidth <= el.clientWidth))
  await button(page, 'Apply').focus()
  await page.keyboard.press('Enter')
  assert.equal(await page.evaluate(() => localStorage.getItem('theme')), 'system')
  await page.emulateMedia({ colorScheme: 'dark' })
  await page.waitForFunction(() => document.documentElement.dataset.theme === 'dark')
  assert.equal(await picker.inputValue(), 'system')
  await picker.selectOption('slate')
  await button(page, 'Cancel').click()
  await page.waitForFunction(() => document.documentElement.dataset.theme === 'dark')
  assert.equal(await picker.inputValue(), 'system')
  assert.equal(await page.evaluate(() => localStorage.getItem('theme')), 'system')
})

test('보관 한도와 전송 설정을 함께 저장하고 네트워크 응답을 표시한다', async (t) => {
  const page = await desktop(t)
  await button(page, '폴더 설정').click()
  await button(page, '성능 및 보관 설정').click()
  await page.getByRole('combobox').selectOption('balanced')
  await page.getByRole('spinbutton').fill('1024')
  await button(page, '다음').click()
  await page.getByText('30%').waitFor()
  await page.getByRole('spinbutton', { name: '최소 여유 MiB' }).fill('512')
  assert.deepEqual(await sent(page, 'policy'), [])
  await button(page, '저장').click()
  await page.getByText('변경한 설정을 저장했습니다.').waitFor()
  const [request] = await sent(page, 'policy')
  assert.equal(request.policy.reserve_mib, 512)
  assert.equal(request.policy.bandwidth_kib, 1024)
  assert.equal(request.policy.profile, 'balanced')
  await page.keyboard.press('Control+,')
  await button(page, '네트워크').click()
  await button(page, '다시 검사').click()
  await page.getByText('12ms').waitFor()
})

test('파일 선택과 패널은 키보드와 창 크기 변경에도 서로 일치한다', async (t) => {
  const page = await desktop(t)
  await page.setViewportSize({ width: 1232, height: 816 })
  await folder(page, '자료').click()
  await button(page, '파일 탐색기').first().click()
  await button(page, 'src').focus()
  await page.keyboard.press('Enter')
  await button(page, 'Header.tsx').focus()
  await page.keyboard.press('ArrowDown')
  const file = button(page, 'Button.tsx')
  assert.equal(await file.getAttribute('aria-pressed'), 'true')
  await page.keyboard.press('Enter')
  const inspector = page.getByRole('complementary')
  await inspector.waitFor()
  assert.match(await inspector.innerText(), /Button.tsx/)
  await page.keyboard.press('Escape')
  await inspector.waitFor({ state: 'hidden' })
  assert.equal(await file.evaluate((el) => el === document.activeElement), true)
  await page.keyboard.press('Enter')
  await inspector.waitFor()
  await page.setViewportSize({ width: 752, height: 498 })
  await inspector.waitFor({ state: 'hidden' })
  assert.equal(await file.getAttribute('aria-pressed'), 'true')
})

test('선택 동기화는 변경 검토를 통과한 경로만 저장한다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').click()
  await button(page, '선택 동기화').click()
  await page.getByRole('checkbox', { name: '[보존]*' }).uncheck()
  await button(page, '변경 검토').click()
  assert.deepEqual(await sent(page, 'policy'), [])
  await button(page, '이전').click()
  assert.equal(await page.getByRole('checkbox', { name: '[보존]*' }).isChecked(), false)
  await button(page, '변경 검토').click()
  await button(page, '저장').click()
  await page.getByText('동기화할 폴더를 변경했습니다.').waitFor()
  const [request] = await sent(page, 'policy')
  assert.equal(request.policy.ignore.at(-1), '\\[보존\\]\\*')
})

test('지문이 다른 요청을 거절할 때 명시적으로 확인하고 폴더는 건드리지 않는다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').waitFor()
  await page.evaluate(() => {
    window.testApp.snapshot.settings.inbox = [
      {
        id: 'incoming',
        share: 'Backup',
        mode: 'send-only',
        device: { id: 'studio', name: 'fedora', port: 7445 },
        fingerprint: 'e'.repeat(64),
        received_at: 3,
      },
    ]
    window.testApp.emit('share-inbox')
  })
  await button(page, '지문 확인').click()
  assert.equal(await button(page, '요청 검토').isDisabled(), true)
  await button(page, '거절').click()
  await button(page, '취소').click()
  assert.deepEqual(await sent(page, 'decline_share'), [])
  await button(page, '거절').click()
  await button(page, '요청 거절').click()
  await heading(page, '요청을 거절했습니다')
  assert.deepEqual(
    (await sent(page, 'decline_share')).map((r) => r.action.id),
    ['incoming'],
  )
  assert.deepEqual(await sent(page, 'accept_share'), [])
  assert.deepEqual(await sent(page, 'add'), [])
})

test('전송을 일시 정지한 동안 마지막 위치를 유지하고 이후 실제 보고에 맞춰 갱신한다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').waitFor()
  await page.evaluate(() => {
    Object.assign(window.testApp.snapshot.states[0], {
      active: 1,
      transfers: [{ send: true, path: 'demo.mov', total: 100000000, done: 68000000 }],
    })
    window.testApp.emit('share-arrived')
  })
  await page.keyboard.press('Control+t')
  await page.getByText('68%', { exact: true }).waitFor()
  await button(page, '일시 정지').click()
  await button(page, '재개').waitFor()
  await page.evaluate(() => {
    Object.assign(window.testApp.snapshot.states[0], { active: 0, transfers: [] })
    window.testApp.emit('share-arrived')
  })
  await page.getByText('68%', { exact: true }).waitFor()
  await button(page, '재개').click()
  await button(page, '일시 정지').waitFor()
  await page.evaluate(() => {
    Object.assign(window.testApp.snapshot.states[0], {
      active: 1,
      transfers: [{ send: true, path: 'demo.mov', total: 100000000, done: 85000000 }],
    })
    window.testApp.emit('share-arrived')
  })
  await page.getByText('85%', { exact: true }).waitFor()
  assert.deepEqual(
    (await sent(page, 'policy')).map((r) => r.policy.paused),
    [true, false],
  )
})

test('연결을 잃으면 마지막 진행 지점을 보존하고 새 전송이 오면 교체한다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').waitFor()
  await page.evaluate(() => {
    const data = window.testApp.snapshot
    data.settings.folders[0].peers = [{ id: 'studio', name: 'fedora', port: 7445 }]
    Object.assign(data.states[0], {
      active: 1,
      transfers: [{ path: 'demo.mov', peer: 'studio', done: 36, total: 100, send: true }],
    })
    window.testApp.emit('share-arrived')
  })
  await page.keyboard.press('Control+t')
  await page.getByText('36%', { exact: true }).waitFor()
  await page.evaluate(() => {
    const data = window.testApp.snapshot
    data.network.Peer.studio.Online = false
    Object.assign(data.states[0], { active: 0, transfers: [] })
    window.testApp.emit('share-arrived')
  })
  await button(page, '네트워크 진단').waitFor()
  await page.getByText('36%', { exact: true }).waitFor()
  await page.evaluate(() => {
    const data = window.testApp.snapshot
    data.network.Peer.studio.Online = true
    Object.assign(data.states[0], {
      active: 1,
      transfers: [{ path: 'demo.mov', peer: 'studio', done: 52, total: 100, send: true }],
    })
    window.testApp.emit('share-arrived')
  })
  await page.getByText('52%', { exact: true }).waitFor()
})

test('뒤로가기는 항상 보이고 선택한 환경설정 메뉴가 맨 앞으로 이동하지 않는다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').waitFor()
  const back = button(page, '뒤로')
  const sidebar = page.locator('.navList .navItem')
  const layout = () =>
    sidebar.evaluateAll((nodes) =>
      nodes.map((node) => {
        const { x, y, width, height } = node.getBoundingClientRect()
        return [node.textContent, x, y, width, height]
      }),
    )
  await page.keyboard.press('Control+,')
  const before = await layout()
  const visible = () => back.evaluate((el) => getComputedStyle(el).opacity)
  assert.equal(await visible(), '1')
  for (const name of ['알림', '정보', '네트워크', '일반']) {
    await button(page.locator('.sidebar'), name).click()
    assert.deepEqual(await layout(), before)
    assert.equal(await sidebar.count(), 4)
  }
  await button(page.locator('.sidebar'), '일반').click()
  await back.click()
  assert.equal(
    await sidebar.evaluateAll(
      (items) => items.find((el) => el.hasAttribute('aria-current'))?.textContent,
    ),
    '네트워크',
  )
})

test('폴더 선택과 탭 이동 후에도 왼쪽 위치와 뒤로가기 순서를 유지한다', async (t) => {
  const page = await desktop(t)
  await page.setViewportSize({ width: 1120, height: 740 })
  const link = page.locator('.folderLink').first()
  await link.waitFor()
  const start = await link.boundingBox()
  await link.click()
  assert.deepEqual(await link.boundingBox(), start)
  await button(page.locator('.detailTabs'), '파일 탐색기').click()
  await button(page, 'src').click()
  await button(page, 'Button.tsx').waitFor()
  await page.keyboard.press('Control+f')
  assert.equal(
    await page.getByRole('searchbox').evaluate((el) => el === document.activeElement),
    true,
  )
  assert.equal(await button(page, 'Button.tsx').isVisible(), true)
  await button(page, '뒤로').click()
  assert.equal(await button(page, '개요').getAttribute('aria-current'), 'page')
})

test('기기 공유와 데이터 보호 메뉴에서 선택 표시만 이동한다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').waitFor()
  const nav = page.locator('.navList')
  for (const [shortcut, links] of [
    ['Control+2', ['받은 요청', '기기 목록', '내 지문']],
    [null, ['버전 기록', '충돌', '삭제 검토']],
  ]) {
    if (shortcut) await page.keyboard.press(shortcut)
    else {
      await button(page, 'TailSync 메뉴').click()
      await button(page, '버전 기록').click()
    }
    for (const name of links) {
      await button(nav, name).click()
      assert.deepEqual(await nav.locator('.navItem').allTextContents(), links)
      assert.equal(await button(nav, name).getAttribute('aria-current'), 'page')
    }
  }
})

async function bounds(locator) {
  await locator.waitFor()
  const { x, y, width, height } = await locator.boundingBox()
  return [x, y, width, height].map(Math.round)
}

test('752×498 창에서 상단 도구, 입력란과 하단 동작을 시안 위치에 배치한다', async (t) => {
  const page = await desktop(t, { empty: true })
  const main = page.getByRole('main')
  const primary = async (label) => {
    const [x, y, w, h] = await bounds(button(main, label))
    assert.deepEqual([x + w, y, h], [727, 421, 30])
  }
  await primary('폴더 추가')
  assert.deepEqual(await bounds(page.locator('.toolbar')), [0, 0, 752, 34])
  assert.deepEqual(await bounds(page.locator('.statusBar')), [0, 474, 752, 24])
  assert.deepEqual(await bounds(page.locator('.sidebar')), [0, 34, 202, 440])
  const centers = await page.locator('.tools svg').evaluateAll((nodes) =>
    nodes.map((el) => {
      const { x, y, width, height } = el.getBoundingClientRect()
      return [Math.round(x + width / 2), Math.round(y + height / 2)]
    }),
  )
  assert.deepEqual(centers, [
    [639, 17],
    [662, 17],
    [685, 17],
    [708, 17],
    [731, 17],
  ])
  await button(main, '폴더 추가').click()
  await main.locator('.input').click()
  await primary('다음')
  assert.deepEqual((await bounds(button(main, '취소'))).slice(0, 2), [227, 421])
  await button(main, '다음').click()
  await primary('등록')
  assert.deepEqual((await bounds(button(main, '이전'))).slice(0, 2), [227, 421])
  await page.keyboard.press('Control+,')
  await heading(page, '일반 설정')
  assert.deepEqual(await bounds(page.locator('.navItem').first()), [10, 88, 182, 40])
  assert.deepEqual(await bounds(main.locator('select').first()), [349, 132, 340, 30])
  const theme = main.getByRole('combobox', { name: '화면 테마' })
  const [tx, ty, tw, th] = await bounds(theme)
  const [, labelY, , labelHeight] = await bounds(main.getByText('화면 테마', { exact: true }))
  assert.equal(labelY + labelHeight / 2, ty + th / 2)
  const login = await bounds(main.getByRole('checkbox'))
  await theme.selectOption('slate')
  const [ax, ay, aw, ah] = await bounds(button(main, '적용'))
  assert.equal(ax + aw, tx + tw)
  assert.ok(ay >= ty + th && ay + ah <= login[1])
  assert.deepEqual(await bounds(main.getByRole('checkbox')), login)
  await button(main, '적용').click()
  assert.deepEqual(await bounds(main.getByRole('checkbox')), login)
  await page.setViewportSize({ width: 1120, height: 740 })
  assert.deepEqual(await bounds(page.locator('.sidebar')), [0, 38, 312, 676])
})

test('작은 창에서 파일 정보가 목록의 버튼을 가리지 않는다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').click()
  await button(page.locator('.detailTabs'), '파일 탐색기').click()
  await button(page, 'src').click()
  await button(page, 'Header.tsx').click()
  assert.deepEqual(await bounds(page.locator('.catalog')), [145, 110, 407, 364])
  assert.deepEqual(await bounds(page.getByRole('complementary')), [552, 110, 200, 364])
  await button(page, 'Button.tsx').click()
  assert.match(await page.getByRole('complementary').innerText(), /Button.tsx/)
})

test('여섯 폴더 탭을 왕복해도 제목·탭·버튼·본문의 경계가 고정된다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').click()
  const tabs = page.locator('.detailTabs button')
  const layout = () =>
    page
      .locator(
        '.sidebar,.folderHead,.folderTitle > button,.detailTabs button,.detail > :nth-child(2),.statusBar',
      )
      .evaluateAll((nodes) =>
        nodes.map((el) => {
          const { x, y, width, height } = el.getBoundingClientRect()
          return [x, y, width, height]
        }),
      )
  for (const [width, height] of [
    [752, 498],
    [1120, 740],
    [1232, 816],
    [462, 420],
  ]) {
    await page.setViewportSize({ width, height })
    const before = await layout()
    for (const index of [1, 2, 3, 4, 5, 0]) {
      await tabs.nth(index).click()
      assert.deepEqual(await layout(), before, `${width}px, ${index + 1}번째 탭`)
      assert.equal(await tabs.nth(index).getAttribute('aria-current'), 'page')
      assert.equal(await page.locator('main').count(), 1)
      assert.equal(await page.locator('.statusBar').count(), 1)
    }
  }
})

test('탐색기 검색 기호와 입력 글자가 경로 행의 중심선에 놓인다', async (t) => {
  const page = await desktop(t)
  await folder(page, '자료').waitFor()
  await page.keyboard.press('Control+f')
  await page.getByRole('searchbox').fill('src')
  for (const [width, height] of [
    [752, 498],
    [1232, 816],
  ]) {
    await page.setViewportSize({ width, height })
    const [bar, box, icon, input] = await page
      .locator('.breadcrumbs,.search,.search svg,.search input')
      .evaluateAll((nodes) =>
        nodes.map((el) => {
          const { x, y, height, width } = el.getBoundingClientRect()
          return {
            x,
            center: y + height / 2,
            height,
            width,
            line: parseFloat(getComputedStyle(el).lineHeight),
          }
        }),
      )
    for (const item of [box, icon, input]) assert.ok(Math.abs(item.center - bar.center) <= 0.5)
    assert.equal(icon.height, width === 752 ? 9 : 15)
    assert.equal(box.height, width === 752 ? 19 : 31)
    assert.equal(input.line, width === 752 ? 12 : 20)
    assert.equal(input.x - icon.x - icon.width, width === 752 ? 4 : 7)
  }
})

test('폴더 안에서 탭을 바꾸면 탐색 경로를 보존하고 다른 폴더로 넘기지 않는다', async (t) => {
  const page = await desktop(t)
  const tabs = page.locator('.detailTabs')
  await folder(page, '자료').click()
  await button(tabs, '파일 탐색기').click()
  await button(page, 'src').click()
  await button(page, 'Header.tsx').waitFor()
  await button(tabs, '변경 기록').click()
  await waitForPending(page, 1)
  await button(tabs, '충돌 0').click()
  await waitForPending(page, 2)
  await page.evaluate(() => {
    window.testApp.pending[1].resolve([])
    window.testApp.pending[0].reject(new Error('이전 탭 오류'))
  })
  await page.getByRole('heading', { name: '모든 충돌을 해결했습니다' }).waitFor()
  assert.doesNotMatch(await page.locator('body').innerText(), /이전 탭 오류/)
  await button(tabs, '파일 탐색기').click()
  await button(page, 'Header.tsx').waitFor()
  await folder(page, '사진').click()
  await button(tabs, '파일 탐색기').click()
  await button(page, 'src').waitFor()
  assert.equal((await sent(page, 'browse')).at(-1).under, '')
})

test('공유 폴더 제거는 확인한 대상에만 적용하고 마지막 폴더를 제거하면 처음 화면으로 돌아간다', async (t) => {
  const page = await desktop(t)
  const dialog = page.getByRole('dialog')
  const remove = button(page.getByRole('main'), '공유 폴더 제거')
  await remove.click()
  assert.match(await dialog.innerText(), /\/test\/자료/)
  assert.match(await dialog.innerText(), /원본 파일과 버전 기록/)
  await page.keyboard.press('Escape')
  await dialog.waitFor({ state: 'hidden' })
  assert.deepEqual(await sent(page, 'remove'), [])
  await folder(page.locator('.sidebar'), '사진').click()
  await remove.click()
  await button(dialog, '취소').click()
  await button(page, '공유 폴더 제거 · 사진').click()
  assert.match(await dialog.innerText(), /\/test\/사진/)
  await button(dialog, '제거').click()
  await folder(page.locator('.sidebar'), '사진').waitFor({ state: 'hidden' })
  await folder(page.locator('.sidebar'), '자료').waitFor()
  assert.deepEqual(await sent(page, 'remove'), [
    { type: 'remove', name: '사진', anchor: 'id-사진' },
  ])
  await folder(page.locator('.sidebar'), '자료').click()
  await button(page.locator('.detailTabs'), '설정').click()
  await remove.click()
  await button(dialog, '제거').click()
  await heading(page, '첫 폴더를 추가하세요')
  assert.equal((await sent(page, 'remove')).length, 2)
  assert.equal(await page.locator('.folderLink').count(), 0)
})

test('공유 폴더 제거가 실패하면 목록과 설정을 유지하고 다시 시도할 수 있다', async (t) => {
  const page = await desktop(t)
  await folder(page.locator('.sidebar'), '자료').waitFor()
  await button(page, '폴더 설정').click()
  await button(page, '기본 정보').click()
  await page.evaluate(() => {
    window.testApp.removeError = '제거 실패'
  })
  const remove = button(page, '공유 폴더 제거')
  await remove.click()
  await button(page.getByRole('dialog'), '제거').click()
  await page
    .getByRole('alert')
    .getByText(/제거 실패/)
    .waitFor()
  await folder(page.locator('.sidebar'), '자료').waitFor()
  await heading(page, '폴더 편집')
  assert.equal(await remove.isEnabled(), true)
})

test('대량 삭제 검토는 폴더별로 끄기만 확인하며 기존 검토를 승인하지 않는다', async (t) => {
  const p = await desktop(t)
  await folder(p, '자료').click()
  await button(p.locator('.detailTabs'), '설정').click()
  const toggle = p.getByRole('checkbox', { name: '대량 삭제 검토' })
  assert.equal(await toggle.isChecked(), true)
  const dialog = p.getByRole('dialog')
  await toggle.click()
  await button(dialog, '취소').click()
  assert.equal(await toggle.isChecked(), true)
  assert.deepEqual(await sent(p, 'deletion_review'), [])
  await p.evaluate(() => {
    window.testApp.snapshot.states[0].summary.review = {
      reason: 'deletion',
      count: 2769,
      token: 'keep',
      sample: [],
    }
    window.testApp.emit('share-arrived')
  })
  const pending = p.getByRole('button', { name: /검토 대기/ })
  await pending.waitFor()
  await toggle.click()
  await button(dialog, '검토 끄기').click()
  await p.waitForFunction(() => !document.querySelector('main input[type=checkbox]').checked)
  assert.deepEqual(await sent(p, 'deletion_review'), [
    { type: 'deletion_review', name: '자료', anchor: 'id-자료', enabled: false },
  ])
  assert.equal(await pending.isVisible(), true)
  assert.deepEqual(await sent(p, 'approve'), [])
  await folder(p.locator('.sidebar'), '사진').click()
  await button(p.locator('.detailTabs'), '설정').click()
  assert.equal(await toggle.isChecked(), true)
  await folder(p.locator('.sidebar'), '자료').click()
  await button(p.locator('.detailTabs'), '설정').click()
  assert.equal(await toggle.isChecked(), false)
  await toggle.click()
  await p.waitForFunction(() => document.querySelector('main input[type=checkbox]').checked)
  assert.equal((await sent(p, 'deletion_review')).at(-1).enabled, true)
  assert.deepEqual(await sent(p, 'approve'), [])
})

test('대량 삭제 검토 설정을 저장하지 못하면 검토가 계속 켜져 있다', async (t) => {
  const p = await desktop(t)
  await button(p, '폴더 설정').click()
  await p.evaluate(() => {
    window.testApp.reviewError = '저장 실패'
  })
  const toggle = p.getByRole('checkbox', { name: '대량 삭제 검토' })
  await toggle.click()
  await button(p.getByRole('dialog'), '검토 끄기').click()
  await p
    .getByRole('alert')
    .getByText(/저장 실패/)
    .waitFor()
  assert.equal(await toggle.isChecked(), true)
  assert.equal(await toggle.isEnabled(), true)
})

test('홈 버튼은 뒤로 옆에서 위치를 유지하고 열린 메뉴와 탐색 기록을 닫는다', async (t) => {
  const p = await desktop(t)
  const home = button(p, '홈')
  const back = button(p, '뒤로')
  for (const [width, height] of [
    [410, 420],
    [462, 420],
    [752, 498],
    [1120, 740],
  ]) {
    await p.setViewportSize({ width, height })
    const start = await bounds(home)
    const [x, , w] = await bounds(back)
    const [title, , tw] = await bounds(p.locator('.brand'))
    assert.ok(x + w <= start[0] && start[0] + start[2] <= title)
    assert.ok(Math.abs(title + tw / 2 - width / 2) <= 1)
    await p.keyboard.press('Control+,')
    await p.getByRole('combobox', { name: '화면 테마' }).selectOption('slate')
    await p.waitForFunction(() => document.documentElement.dataset.theme === 'slate')
    assert.deepEqual(await bounds(home), start)
    if (width < 641) await button(p, '사이드바').click()
    else await button(p, 'TailSync 메뉴').click()
    await home.click()
    await p.getByRole('heading', { name: '자료', exact: true }).waitFor()
    await p.waitForFunction(() => document.documentElement.dataset.theme === 'dark')
    assert.equal(await p.locator('.dismiss').count(), 0)
    assert.equal(await back.isDisabled(), true)
    assert.equal(await home.getAttribute('aria-current'), 'page')
    await p.keyboard.press('Control+f')
    await home.focus()
    await p.keyboard.press('Enter')
    await p.getByRole('heading', { name: '자료', exact: true }).waitFor()
    assert.equal(await back.isDisabled(), true)
  }
})

test('시스템 파일 관리자는 홈·일시 정지 화면에서 공유 루트를, 탐색기에서 현재 경로를 연다', async (t) => {
  const p = await desktop(t)
  const open = p.getByRole('button', { name: /^(Finder|탐색기|파일 관리자)에서 열기$/ })
  await open.click()
  await folder(p, '자료').click()
  await button(p.locator('.detailTabs'), '파일 탐색기').click()
  await button(p, 'src').click()
  await button(p, 'Header.tsx').waitFor()
  await open.click()
  await button(p.locator('.detailTabs'), '개요').click()
  await button(p.locator('.folderTitle'), '일시 정지').click()
  await button(p.locator('.folderTitle'), '재개').waitFor()
  await open.click()
  assert.deepEqual(
    (await sent(p, 'show_directory')).map((r) => [r.name, r.under]),
    [
      ['자료', ''],
      ['자료', 'src'],
      ['자료', ''],
    ],
  )
  await p.evaluate(() => {
    window.testApp.openError = '폴더를 찾을 수 없습니다.'
  })
  await open.click()
  await p
    .getByRole('alert')
    .getByText(/폴더를 찾을 수 없습니다/)
    .waitFor()
  assert.equal(await button(p.locator('.detailTabs'), '개요').getAttribute('aria-current'), 'page')
})
