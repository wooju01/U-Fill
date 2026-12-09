import { useEffect, useState } from 'react'

// 글을 타자 치듯 조금씩 보여 준다. target이 늘어나면(스트림으로 문장이 더 오면) 이어서 친다.
// 밀린 글자가 많으면 더 빨리 쳐서 너무 늦게 끝나지 않게 한다. enabled=false면 바로 전부 보여 준다.
export function useTypewriter(target, enabled = true) {
  const [shown, setShown] = useState(enabled ? '' : target)

  useEffect(() => {
    if (!enabled) {
      setShown(target)
      return undefined
    }
    // 최종 답변이 스트림과 달라지면(예: 숫자 검사로 차단) 이어 치지 않고 바로 바꾼다
    if (!target.startsWith(shown)) {
      setShown(target)
      return undefined
    }
    if (shown.length >= target.length) return undefined
    const timer = setTimeout(() => {
      const step = Math.max(1, Math.ceil((target.length - shown.length) / 25))
      setShown(target.slice(0, shown.length + step))
    }, 18)
    return () => clearTimeout(timer)
  }, [target, shown, enabled])

  return { shown, typing: shown.length < target.length }
}
