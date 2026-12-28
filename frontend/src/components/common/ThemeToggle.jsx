import { useTheme } from '../../hooks/theme.js'
import Icon from './Icon.jsx'

// 밝게·어둡게 바꾸는 버튼 (왼쪽 아이콘 줄·휴대폰 머리줄·채팅 머리줄이 같이 씀)
export default function ThemeToggle({ className = '', children }) {
  const [theme, toggle] = useTheme()
  const label = theme === 'dark' ? '밝은 화면으로' : '어두운 화면으로'
  return (
    <button type="button" onClick={toggle} aria-label={label} title={label} className={className}>
      <Icon name={theme === 'dark' ? 'sun' : 'moon'} className="h-6 w-6" />
      {children}
    </button>
  )
}
