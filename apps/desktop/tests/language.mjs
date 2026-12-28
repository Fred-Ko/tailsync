import assert from 'node:assert/strict'
import { test } from 'node:test'
import { button, desktop, folder } from './fixture.mjs'

async function assertLanguage(page, lang) {
  // 시작 화면에서도 언어가 전달된다. 단축키가 연결된 본 화면까지 기다린다.
  await page.getByRole('main').waitFor()
  await page.waitForFunction((current) => {
    const locale = window.testApp.requests.filter((event) => event.type === 'locale').at(-1)
    return document.documentElement.lang === current && locale?.ko === (current === 'ko')
  }, lang)
}

test('영어 첫 실행에서 폴더 추가와 기기 공유를 안내하고 트레이 오류를 영어로 알린다', async (t) => {
  const page = await desktop(t, { locale: 'en-US', empty: true })
  await page.getByRole('heading', { name: 'Add your first folder' }).waitFor()
  await assertLanguage(page, 'en')
  assert.equal(await page.evaluate(() => localStorage.getItem('lang')), null)
  await button(page.getByRole('main'), 'Add folder').click()
  await page.getByText('Choose folder', { exact: true }).click()
  await button(page, 'Next').click()
  await button(page, 'Register').click()
  await button(page, 'Share folder').waitFor()
  await page.evaluate(() => window.testApp.emit('tray-error'))
  await page.getByText('Tray command failed. Please try again.').waitFor()
  await page.setViewportSize({ width: 410, height: 420 })
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
})

test('한국어 기기에서 고른 영어를 재시작 후에도 유지하고 시스템 언어로 돌아간다', async (t) => {
  const page = await desktop(t, { locale: 'ko-KR', empty: true })
  await assertLanguage(page, 'ko')
  await page.keyboard.press('Control+,')
  await page.getByRole('combobox', { name: '언어' }).selectOption('en')
  await assertLanguage(page, 'en')
  await page.getByRole('heading', { name: 'General settings' }).waitFor()
  await page.reload()
  await page.getByRole('heading', { name: 'Add your first folder' }).waitFor()
  await assertLanguage(page, 'en')
  await page.keyboard.press('Control+,')
  const language = page.getByRole('combobox', { name: 'Language' })
  assert.equal(await language.inputValue(), 'en')
  await language.selectOption('system')
  await assertLanguage(page, 'ko')
  await page.getByRole('heading', { name: '일반 설정' }).waitFor()
})

test('다른 언어 환경에서는 영어로 시작하며 저장소가 차단되어도 언어를 바꾼다', async (t) => {
  const page = await desktop(t, { locale: 'de-DE', empty: true, storageBlocked: true })
  await page.getByRole('heading', { name: 'Add your first folder' }).waitFor()
  await assertLanguage(page, 'en')
  await page.keyboard.press('Control+,')
  await page.getByRole('combobox', { name: 'Language' }).selectOption('ko')
  await assertLanguage(page, 'ko')
  await page.getByRole('combobox', { name: '언어' }).selectOption('en')
  await assertLanguage(page, 'en')
  await page.getByText('Settings could not be saved. Changes apply to this session only.').waitFor()
})

test('영어 공유 화면에서 잘못된 지문을 안내하고 사용자 폴더 이름은 보존한다', async (t) => {
  const page = await desktop(t, { locale: 'en-GB' })
  await folder(page, '자료').click()
  const main = page.getByRole('main')
  await button(main, 'Share folder').click()
  await main.getByRole('combobox').selectOption('studio')
  await page.evaluate(() => {
    window.testApp.fingerprint = 'invalid'
  })
  await button(main, 'Read remote fingerprint').click()
  await main.getByText(/The device returned an invalid certificate fingerprint/).waitFor()
  assert.equal(await button(main, 'Send request').count(), 0)
})

test('영어로 파일 한 개의 삭제 범위를 확인하고 마지막 승인까지 요청을 보류한다', async (t) => {
  const page = await desktop(t, { locale: 'en-US' })
  await folder(page, '자료').waitFor()
  await page.evaluate(() => {
    window.testApp.snapshot.states[0].summary.review = {
      token: 'single',
      count: 1,
      sample: ['자료.txt'],
      sizes: [1024],
      reason: 'incoming-delete',
      device: 'fedora',
    }
    window.testApp.emit('share-arrived')
  })
  await button(page, 'Review list').click()
  await page.getByText('1 change on hold.', { exact: true }).waitFor()
  await button(page, 'Review list').click()
  await page.getByRole('heading', { name: 'Deletion · 1 item', exact: true }).waitFor()
  await page.getByText('자료.txt', { exact: true }).waitFor()
  await page.getByRole('checkbox').check()
  await button(page, 'Review and approve').click()
  await page.getByRole('heading', { name: 'Delete 1 file?', exact: true }).waitFor()
  const approvals = () =>
    page.evaluate(() => window.testApp.requests.filter((r) => r.action?.op === 'approve').length)
  assert.equal(await approvals(), 0)
  await button(page, 'Approve deletion').click()
  await page.getByText('Approved 1 change.', { exact: true }).waitFor()
  assert.equal(await approvals(), 1)
})

test('시스템 언어가 바뀌면 자동 설정만 따라가고 사용자가 고른 한국어는 보존한다', async (t) => {
  const page = await desktop(t, { locale: 'en-US', empty: true })
  await assertLanguage(page, 'en')
  const changeSystem = (locale) =>
    page.evaluate((newLocale) => {
      Object.defineProperty(navigator, 'languages', { configurable: true, value: [newLocale] })
      window.dispatchEvent(new Event('languagechange'))
    }, locale)
  await changeSystem('ko-KR')
  await assertLanguage(page, 'ko')
  await page.keyboard.press('Control+,')
  await page.getByRole('combobox', { name: '언어' }).selectOption('ko')
  await changeSystem('en-US')
  await page.reload()
  await assertLanguage(page, 'ko')
  await page.getByRole('heading', { name: '첫 폴더를 추가하세요' }).waitFor()
})
