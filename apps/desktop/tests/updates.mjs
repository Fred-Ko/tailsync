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

test('앱 정보 화면의 도마뱀 아이콘은 배경과 모서리가 투명하다', async (t) => {
  const p = await about(t)
  const icon = await p.locator('img.app-icon').evaluate(async (img) => {
    await img.decode()
    const canvas = document.createElement('canvas')
    canvas.width = img.naturalWidth
    canvas.height = img.naturalHeight
    const ctx = canvas.getContext('2d')
    ctx.drawImage(img, 0, 0)
    const pixels = ctx.getImageData(0, 0, canvas.width, canvas.height).data
    const alpha = pixels.filter((_, index) => index % 4 === 3)
    return {
      corners: [alpha[0], alpha[canvas.width - 1], alpha.at(-canvas.width), alpha.at(-1)],
      opaque: alpha.some((a) => a === 255),
      transparent: alpha.filter((a) => a === 0).length / alpha.length,
    }
  })
  assert.deepEqual(icon.corners, [0, 0, 0, 0])
  assert.ok(icon.opaque && icon.transparent > 0.4)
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
  const auto = p.getByRole('checkbox', { name: /업데이트 확인/ })
  assert.equal(await auto.isChecked(), false)
  await auto.check()
  await p.waitForFunction(() => window.testApp.policies.at(-1) === 'check')
  await p.evaluate(() => {
    window.testApp.background.onmessage({ stage: 'checking' })
    window.testApp.background.onmessage({ stage: 'available', version: '1.0.0-rc.3+build.11' })
  })
  await button(p, '업데이트 설치').waitFor()
  assert.equal(await p.evaluate(() => localStorage.getItem('checkUpdates')), 'yes')
  await button(p, '일반').click()
  await button(p, '새 업데이트 보기').click()
  await p.getByText(/빌드 11/).waitFor()
  await auto.uncheck()
  assert.equal(await p.evaluate(() => localStorage.getItem('checkUpdates')), 'no')
  assert.deepEqual(await p.evaluate(() => window.testApp.policies), ['off', 'check', 'off'])
  assert.deepEqual(await p.evaluate(() => window.testApp.updates), [])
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
  assert.deepEqual(await p.evaluate(() => window.testApp.policies), [])
})

test('기존의 자동 확인 설정에는 설치 권한이 없고 명시적인 선택만 유지한다', async (t) => {
  const p = await about(t)
  const check = p.getByRole('checkbox', { name: /Check for updates at startup/ })
  const install = p.getByRole('checkbox', { name: 'Install updates automatically' })
  const policy = (mode) => p.waitForFunction((v) => window.testApp.policies.at(-1) === v, mode)
  await policy('off')
  assert.equal(await install.isChecked(), false)
  await check.check()
  await policy('check')
  await p.reload()
  await policy('check')
  await button(p, 'Settings').click()
  await button(p, 'About').click()
  assert.ok(await check.isChecked())
  assert.equal(await install.isChecked(), false)
  await install.check()
  await policy('install')
  assert.equal(await p.evaluate(() => localStorage.getItem('checkUpdates')), 'install')
  await p.reload()
  await policy('install')
  assert.deepEqual(await p.evaluate(() => window.testApp.policies), ['install'])
  assert.deepEqual(await p.evaluate(() => window.testApp.updates), [])
  await button(p, 'Settings').click()
  await button(p, 'About').click()
  assert.ok(await install.isChecked())
  await p.evaluate(() =>
    window.testApp.background.onmessage({ stage: 'available', version: '1.0.0-rc.3+build.12' }),
  )
  await button(p, 'Install now').waitFor()
  await install.uncheck()
  await policy('check')
  assert.ok(await check.isChecked())
  await button(p, 'Install update').waitFor()
  await check.uncheck()
  await policy('off')
  assert.equal(await p.evaluate(() => localStorage.getItem('checkUpdates')), 'no')
})

test('테마 미리보기와 폴더 편집 동안에는 자동 재시작을 보류한다', async (t) => {
  const p = await about(t, 'ko-KR')
  const policy = (mode) => p.waitForFunction((v) => window.testApp.policies.at(-1) === v, mode)
  await p.getByRole('checkbox', { name: '업데이트 자동 설치' }).check()
  await policy('install')
  await button(p, '일반').click()
  await p.getByRole('combobox', { name: '화면 테마' }).selectOption('light')
  await policy('check')
  await button(p, '취소').click()
  await policy('install')
  await button(p, '폴더 추가').click()
  await policy('check')
  await button(p, '뒤로').click()
  await policy('install')
  assert.equal(await p.evaluate(() => localStorage.getItem('checkUpdates')), 'install')
  assert.deepEqual(await p.evaluate(() => window.testApp.policies), [
    'off',
    'install',
    'check',
    'install',
    'check',
    'install',
  ])
  assert.deepEqual(await p.evaluate(() => window.testApp.updates), [])
})

test('자동 설치의 진행률과 검증 실패를 표시하고 해제한 채널의 늦은 알림은 무시한다', async (t) => {
  const p = await about(t)
  await p.setViewportSize({ width: 410, height: 420 })
  const install = p.getByRole('checkbox', { name: 'Install updates automatically' })
  await install.check()
  await p.waitForFunction(() => window.testApp.policies.at(-1) === 'install')
  await p.evaluate(() => window.testApp.background.onmessage({ stage: 'current' }))
  await p.getByText('Up to date.').waitFor()
  await p.evaluate(() => {
    const { background } = window.testApp
    window.testApp.previous = background
    background.onmessage({ stage: 'downloading', percent: 56 })
  })
  const progress = p.getByRole('progressbar', { name: 'Downloading update' })
  assert.equal(await progress.getAttribute('value'), '56')
  assert.ok(await install.isDisabled())
  await p.evaluate(() =>
    window.testApp.background.onmessage({ stage: 'failed', reason: 'verification' }),
  )
  await p
    .getByRole('alert')
    .getByText(/could not be verified/)
    .waitFor()
  await install.uncheck()
  await p.waitForFunction(() => window.testApp.policies.at(-1) === 'check')
  await p.evaluate(() => window.testApp.previous.onmessage({ stage: 'installing' }))
  assert.equal(await p.getByRole('alert').count(), 1)
  assert.ok(await p.getByRole('main').evaluate((el) => el.scrollWidth <= el.clientWidth))
})
