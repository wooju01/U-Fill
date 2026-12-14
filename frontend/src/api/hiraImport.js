import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'
import { CONSENT_VERSION, DOSE_PDF_FIELDS, FIELDS, MAX_FILE_BYTES, VISIT_PDF_FIELDS } from './hiraFormat.js'

export { FIELDS, DOSE_PDF_FIELDS, VISIT_PDF_FIELDS, CONSENT_VERSION }
export { CONSENT_FULL_TEXT, CONSENT_TITLE } from './hiraFormat.js'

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

// PDF 파일 검사 (드래그로 올린 파일에도 같은 검사를 쓴다). 통과하면 파일 그대로 돌려준다.
export function checkHiraPdf(file) {
  if (!file) return null
  if (file.size > MAX_FILE_BYTES) {
    throw new Error(`${file.name}: 파일이 너무 큽니다. 20MB 이하만 올릴 수 있습니다.`)
  }
  if (!/\.pdf$/i.test(file.name)) {
    throw new Error(`${file.name}: PDF 파일만 올릴 수 있습니다. 심평원 내 진료정보 열람에서 받은 PDF를 올려주세요.`)
  }
  return file
}

// ---- 심평원 내 진료정보 열람(PDF) 가져오기 ----
// 파일 열기·복호화·파싱은 워커(브라우저 안)에서만 한다. 서버에는 행 데이터만 JSON으로 간다.

// PDF 파싱. files는 <input>의 File 한 개 또는 여러 개, birthdate는 생년월일 8자리.
// 파일마다 표 제목으로 투약·진료를 구분하므로, 기본진료내역과 처방조제정보를 바꿔 올려도 된다.
// 파일별 내역(perFile)과 합친 {doses, visits, skipped}을 돌려준다.
export async function hiraPdfToData(files, birthdate) {
  const list = (Array.isArray(files) ? files : [files]).filter(Boolean)
  if (!list.length) {
    throw new Error('PDF 파일을 하나 이상 올려주세요.')
  }
  const perFile = []
  for (const file of list) {
    if (file.size > MAX_FILE_BYTES) {
      throw new Error(`${file.name}: 파일이 너무 큽니다. 20MB 이하만 올릴 수 있습니다.`)
    }
    if (!/\.pdf$/i.test(file.name)) {
      throw new Error(`${file.name}: PDF 파일만 올릴 수 있습니다. 심평원 내 진료정보 열람에서 받은 PDF를 올려주세요.`)
    }
    const raw = new Uint8Array(await file.arrayBuffer())
    try {
      const data = await runHiraPdfWorker(raw, birthdate)
      perFile.push({ name: file.name, doses: data.doses, visits: data.visits, skipped: data.skipped })
    } catch (err) {
      // 어느 파일에서 막혔는지 알 수 있게 파일 이름을 붙인다 (상병 미표시 등)
      throw new Error(`${file.name}: ${(err && err.message) || err}`)
    }
  }
  return {
    perFile,
    doses: perFile.flatMap((f) => f.doses),
    visits: perFile.flatMap((f) => f.visits),
    skipped: perFile.reduce((s, f) => s + (f.skipped || 0), 0),
  }
}

function runHiraPdfWorker(bytes, birthdate) {
  return new Promise((resolve, reject) => {
    const worker = new Worker(new URL('./hiraPdfWorker.js', import.meta.url), { type: 'module' })
    const timer = setTimeout(() => {
      worker.terminate()
      reject(new Error('파일 처리에 시간이 초과되었습니다.'))
    }, WORKER_TIMEOUT_MS)
    worker.onmessage = (e) => {
      clearTimeout(timer)
      worker.terminate()
      if (e.data.ok) resolve({ doses: e.data.doses, visits: e.data.visits, skipped: e.data.skipped })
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

// 편집된 투약·진료 행을 서버로 보낸다 (파일·생년월일은 보내지 않음).
// consentVersion은 불러오기 때 동의한 동의서 버전. 없으면 서버가 422로 막는다.
export function importHiraPdfData(doses, visits, consentVersion) {
  const cleanDoses = (doses || []).map((r) =>
    Object.fromEntries(DOSE_PDF_FIELDS.map((f) => [f.key, String(r[f.key] ?? '')]))
  )
  const cleanVisits = (visits || []).map((r) =>
    Object.fromEntries(VISIT_PDF_FIELDS.map((f) => [f.key, String(r[f.key] ?? '')]))
  )
  return request(ENDPOINTS.medicationsImportPdf, {
    method: 'POST',
    json: { doses: cleanDoses, visits: cleanVisits, consent_version: consentVersion || '' },
  })
}
