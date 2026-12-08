import { defineConfig, loadEnv } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'

// Tailwind v4는 @tailwindcss/vite 플러그인으로 연결한다 (tailwind.config.js 없음)
export default defineConfig(({ mode }) => {
  const env = loadEnv(mode, process.cwd(), '')
  const target = env.VITE_API_PROXY_TARGET
  return {
    plugins: [react(), tailwindcss()],
    server: {
      // 개발 중에는 백엔드로 프록시해서 CORS 설정 없이 호출한다
      proxy: target ? { '/api': target, '/health': target } : undefined,
    },
  }
})
