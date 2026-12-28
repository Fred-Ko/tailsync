import assert from 'node:assert/strict'
import { test } from 'node:test'
import { button, desktop } from './fixture.mjs'

async function about(t, locale = 'en-US', build = 9) {
  const page = await desktop(t, { locale, build, empty: true })
  await button(page, locale === 'ko-KR' ? '설정' : 'Settings').click()
  await button(page, locale === 'ko-KR' ? '정보' : 'About').click()
  return page
}

test('수동 확인은 최신 버전이면 설치를 요청하지 않는다', async (t) => {
  const p = await about(t)
  await p.getByText(/Build 9/).waitFor()
  assert.deepEqual(await p.evaluate(() => window.testApp.updates), [])
  await button(p, 'Check for updates').click()
  await p.getByText('Up to date.').waitFor()
  assert.equal(await button(p, 'Install update').count(), 0)
  assert.deepEqual(await p.evaluate(() => window.testApp.updates.map((r) => r.cmd)), [
    'check_update',
  ])
})

test('설치를 승인한 버전만 전달하고 다운로드가 실패하면 늦은 진행률을 무시한다', async (t) => {
  const p = await about(t)
  await p.setViewportSize({ width: 410, height: 420 })
  await p.evaluate(() => {
    window.testApp.updater = (cmd, args) => {
      if (cmd === 'check_update') return '1.0.0-rc.3+build.10'
      return new Promise((_, reject) => {
        window.testApp.progress = args.progress
        window.testApp.rejectUpdate = reject
        args.progress.onmessage({ stage: 'downloading', percent: 37 })
      })
    }
  })
  await button(p, 'Check for updates').click()
  await p.getByText(/Build 10/).waitFor()
  await button(p, 'Install update').click()
  const modal = p.getByRole('dialog')
  await button(modal, 'Cancel').click()
  await modal.waitFor({ state: 'hidden' })
  assert.equal(await p.evaluate(() => window.testApp.updates.length), 1)
  await button(p, 'Install update').click()
  await button(modal, 'Install and restart').click()
  const progress = p.getByRole('progressbar', { name: 'Downloading update' })
  assert.equal(await progress.getAttribute('value'), '37')
  assert.equal(await button(p, 'Install update').count(), 0)
  assert.equal(await p.evaluate(() => window.testApp.updates[1].version), '1.0.0-rc.3+build.10')
  await p.evaluate(() => window.testApp.rejectUpdate('verification'))
  await p
    .getByRole('alert')
    .getByText(/could not be verified/)
    .waitFor()
  await p.evaluate(() => window.testApp.progress.onmessage({ stage: 'installing' }))
  assert.equal(await p.getByRole('alert').count(), 1)
  assert.equal(await p.evaluate(() => window.testApp.updates.length), 2)
  assert.ok(await p.getByRole('main').evaluate((el) => el.scrollWidth <= el.clientWidth))
})

test('자동 확인은 선택한 기기에서만 실행하고 설치 승인을 기다린다', async (t) => {
  const p = await about(t, 'ko-KR')
  await p.evaluate(() => {
    window.testApp.updater = () => '1.0.0-rc.3+build.11'
  })
  const auto = p.getByRole('checkbox', { name: /업데이트 확인/ })
  assert.equal(await auto.isChecked(), false)
  await auto.check()
  await button(p, '업데이트 설치').waitFor()
  assert.equal(await p.evaluate(() => localStorage.getItem('checkUpdates')), 'yes')
  await button(p, '일반').click()
  await button(p, '새 업데이트 보기').click()
  await p.getByText(/빌드 11/).waitFor()
  await auto.uncheck()
  assert.equal(await p.evaluate(() => localStorage.getItem('checkUpdates')), 'no')
  assert.deepEqual(await p.evaluate(() => window.testApp.updates.map((r) => r.cmd)), [
    'check_update',
  ])
})

test('업데이트 확인이 진행 중이면 재요청하지 않고 실패 후 다시 확인한다', async (t) => {
  const p = await about(t, 'ko-KR')
  await p.evaluate(() => {
    window.testApp.updater = () =>
      new Promise((_, reject) => {
        window.testApp.failCheck = reject
      })
  })
  await button(p, '업데이트 확인').click()
  assert.ok(await button(p, '확인 중…').isDisabled())
  await p.evaluate(() => {
    window.testApp.failCheck('check')
    window.testApp.updater = () => null
  })
  await p
    .getByRole('alert')
    .getByText(/업데이트를 확인하지/)
    .waitFor()
  await button(p, '업데이트 확인').click()
  await p.getByText('최신 버전입니다.').waitFor()
  assert.equal(await p.evaluate(() => window.testApp.updates.length), 2)
})

test('배포 빌드 번호가 없는 앱에서는 업데이트를 시작하지 않는다', async (t) => {
  const p = await about(t, 'en-US', null)
  await p.getByText('Update checks are available in release builds.').waitFor()
  assert.equal(await button(p, 'Check for updates').count(), 0)
  assert.deepEqual(await p.evaluate(() => window.testApp.updates), [])
})
