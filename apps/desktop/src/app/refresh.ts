type Intent = 'poll' | 'refresh' | 'start'

// 조회가 느려져도 대기열은 한 칸으로 제한한다. 사용자 요청과 기기 이벤트는
// 진행 중인 조회 뒤에 한 번 더 반영하고, 타이머만 중복됐다면 추가 조회를 생략한다.
export function createRefresh(load: (start: boolean) => Promise<void>) {
  let next: Intent | undefined
  let running: Promise<void> | undefined
  async function drain() {
    try {
      while (next) {
        const intent = next
        next = undefined
        await load(intent === 'start')
      }
    } finally {
      running = undefined
    }
  }
  return function refresh(intent: Intent = 'refresh') {
    if (!running || intent === 'start' || (intent === 'refresh' && !next)) next = intent
    running ??= Promise.resolve().then(drain)
    return running
  }
}
