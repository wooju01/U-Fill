import { useCallback, useEffect, useState } from 'react'

// 화면이 열릴 때 API를 한 번 부르고 {data, error, loading, reload}를 돌려준다
export function useApi(fn, deps = []) {
  const [state, setState] = useState({ data: null, error: null, loading: true })
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const load = useCallback(fn, deps)

  const reload = useCallback(() => {
    // 데이터가 이미 있으면 로딩 화면 없이 뒤에서 갱신 (조용한 업데이트).
    // 첫 진입·에러 뒤(데이터 없음)에는 그대로 로딩을 보여준다
    setState((s) => ({ ...s, loading: s.data == null }))
    load()
      .then((data) => setState({ data, error: null, loading: false }))
      .catch((error) => setState({ data: null, error, loading: false }))
  }, [load])

  useEffect(reload, [reload])
  return { ...state, reload }
}
