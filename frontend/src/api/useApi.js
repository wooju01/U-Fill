import { useCallback, useEffect, useState } from 'react'

// 화면이 열릴 때 API를 한 번 부르고 {data, error, loading, reload}를 돌려준다
export function useApi(fn, deps = []) {
  const [state, setState] = useState({ data: null, error: null, loading: true })
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const load = useCallback(fn, deps)

  const reload = useCallback(() => {
    setState((s) => ({ ...s, loading: true }))
    load()
      .then((data) => setState({ data, error: null, loading: false }))
      .catch((error) => setState({ data: null, error, loading: false }))
  }, [load])

  useEffect(reload, [reload])
  return { ...state, reload }
}
