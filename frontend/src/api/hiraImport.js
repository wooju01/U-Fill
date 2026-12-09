import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'
import { FIELDS, MAX_FILE_BYTES } from './hiraFormat.js'

export { FIELDS }

// 심평원 '내가 먹는 약 한눈에' 엑셀 가져오기.
// 파일 열기·복호화·파싱은 워커(브라우저 안)에서만 한다. 서버에는 행 데이터만 JSON으로 간다.
// 파일·생년월일은 네트워크로 나가지 않는다.

// 워커 응답 대기 상한 (60초)
const WORKER_TIMEOUT_MS = 60000

// 복호화→파싱. file은 <input>의 File, birthdate는 생년월일 8자리. 편집 가능한 행 목록을 돌려준다.
export async function hiraFileToRows(file, birthdate) {
  if (file.size > MAX_FILE_BYTES) {
    throw new Error('파일이 너무 큽니다. 20MB 이하만 올릴 수 있습니다.')
  }
  const raw = new Uint8Array(await file.arrayBuffer())
  return runHiraWorker(raw, birthdate)
}

function runHiraWorker(bytes, birthdate) {
  return new Promise((resolve, reject) => {
    const worker = new Worker(new URL('./hiraWorker.js', import.meta.url), { type: 'module' })
    const timer = setTimeout(() => {
      worker.terminate()
      reject(new Error('파일 처리에 시간이 초과되었습니다.'))
    }, WORKER_TIMEOUT_MS)
    worker.onmessage = (e) => {
      clearTimeout(timer)
      worker.terminate()
      if (e.data.ok) resolve(e.data.rows)
      else reject(new Error(e.data.message))
    }
    worker.onerror = (err) => {
      clearTimeout(timer)
      worker.terminate()
      reject(new Error(`파일 처리에 실패했습니다. (${(err && err.message) || '알 수 없음'})`))
    }
    // 버퍼를 넘기면 복사 없이 워커가 가져간다
    worker.postMessage({ bytes: bytes.buffer, birthdate }, [bytes.buffer])
  })
}

// 편집된 행을 서버로 보낸다 (파일·생년월일은 보내지 않음).
export function importHiraRows(rows) {
  const clean = rows.map((r) =>
    Object.fromEntries(FIELDS.map((f) => [f.key, String(r[f.key] ?? '')]))
  )
  return request(ENDPOINTS.medicationsImport, { method: 'POST', json: { rows: clean } })
}
