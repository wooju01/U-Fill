import { useEffect, useState } from 'react'

// 화면 모드: 밝게·어둡게. 고른 값은 브라우저(localStorage)에 기억하고, 고른 적이 없으면 기기 설정을 따른다.
// 어두운 색은 styles/index.css의 .dark가 정한다 (index.html의 짧은 스크립트가 그리기 전에 같은 값을 미리 적용)
const KEY = 'ufill.theme'
const listeners = new Set()

function current() {
  return document.documentElement.classList.contains('dark') ? 'dark' : 'light'
}

export function setTheme(theme) {
  document.documentElement.classList.toggle('dark', theme === 'dark')
  try {
    localStorage.setItem(KEY, theme)
  } catch {
    // 저장이 막힌 브라우저면 이번 탭에서만
  }
  listeners.forEach((fn) => fn(theme))
}

export function useTheme() {
  const [theme, set] = useState(current)
  useEffect(() => {
    listeners.add(set)
    return () => listeners.delete(set)
  }, [])
  return [theme, () => setTheme(theme === 'dark' ? 'light' : 'dark')]
}
