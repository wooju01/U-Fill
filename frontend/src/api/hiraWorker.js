// 심평원 엑셀 복호화·파싱 워커. 무거운 작업이라 메인 스레드와 분리한다.
// 파일·생년월일은 이 워커 안에서만 쓰고 서버로 보내지 않는다.
import { OfficeFile, OleFileIO } from 'office-crypto'
import { read as readWorkbook, utils as sheetUtils } from 'xlsx'
import { FIELDS, MAX_ROWS, assertBirthdate } from './hiraFormat.js'

// 암호 엑셀(.xls)을 푼다. 암호가 없으면 원본을 그대로 돌려준다.
export function unlockHiraFile(bytes, birthdate) {
  let file
  try {
    file = OfficeFile(bytes)
  } catch (e) {
    throw new Error(`파일 형식을 읽을 수 없습니다 (${shortError(e)}). 심평원 엑셀 그대로 올려주세요.`)
  }
  if (!file.isEncrypted()) return bytes
  assertBirthdate(birthdate)
  const password = birthdate.trim()
  try {
    try {
      file.loadKey({ password, verifyPassword: true })
    } catch {
      // 검증 방식이 파일과 다르면 검증 없이 복호화를 시도한다
      file.loadKey({ password })
    }
    return file.decrypt()
  } catch (e) {
    // 비밀번호 틀림·지원하지 않는 암호 방식·파일 손상 모두 여기서 걸린다
    throw new Error(
      `파일을 열 수 없습니다. 생년월일 8자리를 확인하세요. (기술정보: ${shortError(e)} / 암호방식: ${detectEncryption(bytes)})`
    )
  }
}

// 오류 객체에서 한 줄 설명만 뽑는다.
function shortError(e) {
  return String((e && e.message) || e || '알 수 없음').split('\n')[0].slice(0, 120)
}

// 암호정보 헤더에서 방식 버전을 읽는다 (예: v2.2=구형 RC4, v3.2=표준, v4.4=Agile).
function detectEncryption(bytes) {
  try {
    const ole = new OleFileIO(bytes)
    if (!ole.exists('EncryptionInfo')) return '암호정보 없음'
    const info = ole.openstream('EncryptionInfo').getValue()
    if (info.length < 4) return '헤더 손상'
    const view = new DataView(info.buffer, info.byteOffset, info.byteLength)
    return `v${view.getUint16(0, true)}.${view.getUint16(2, true)}`
  } catch {
    return '확인 불가'
  }
}

// 워크북에서 약 정보 행을 뽑는다. 키워드가 가장 많이 맞는 행을 헤더로 본다.
// (첫 행 안내문에도 '의약품'이 들어 있어 단순 포함 검색은 어긋난다)
function scoreHeaderRow(cells) {
  const norm = cells.map((c) => String(c).replace(/\s/g, ''))
  let score = 0
  for (const { keywords } of FIELDS) {
    if (norm.some((h) => keywords.some((k) => h.includes(k)))) score++
  }
  return score
}

export function parseHiraWorkbook(bytes) {
  // 읽기 때 행 상한을 건다. MAX_ROWS는 출력만 자르고 파싱은 시트 전체를 펼치므로,
  // crafted 대용량 시트가 워커 메모리를 먼저 터뜨린다 (헤더 탐색 10행 + 데이터 여유분)
  const sheet = readWorkbook(bytes, { type: 'array', sheetRows: 10 + MAX_ROWS * 2 }).Sheets
  const first = sheet[Object.keys(sheet)[0]]
  const grid = sheetUtils.sheet_to_json(first, { header: 1, defval: '' })
  let headerAt = -1
  let best = 1
  for (let i = 0; i < Math.min(grid.length, 10); i++) {
    const s = scoreHeaderRow(grid[i])
    if (s > best) {
      best = s
      headerAt = i
    }
  }
  if (headerAt < 0) throw new Error('약품 내역 표를 찾지 못했습니다. 심평원 엑셀 그대로 올려주세요.')
  const header = grid[headerAt].map((c) => String(c).replace(/\s/g, ''))
  const colIndex = {}
  for (const { key, keywords } of FIELDS) {
    colIndex[key] = header.findIndex((h) => keywords.some((k) => h.includes(k)))
  }
  if (colIndex['product_name'] < 0) throw new Error('제품명 열을 찾지 못했습니다. 심평원 엑셀 그대로 올려주세요.')
  const rows = []
  for (const line of grid.slice(headerAt + 1)) {
    const get = (key) => (colIndex[key] < 0 ? '' : String(line[colIndex[key]] ?? '').trim())
    const row = {}
    for (const { key } of FIELDS) row[key] = get(key)
    if (!row.product_name && Object.values(row).every((v) => !v)) continue
    rows.push(row)
    if (rows.length >= MAX_ROWS) break
  }
  if (!rows.length) throw new Error('가져올 약 정보가 없습니다.')
  return rows
}

// 워커 진입점. 버퍼는 전송받아 복사 없이 쓴다.
self.onmessage = async (e) => {
  const { bytes, birthdate } = e.data
  try {
    const plain = unlockHiraFile(new Uint8Array(bytes), birthdate)
    const rows = parseHiraWorkbook(plain)
    self.postMessage({ ok: true, rows })
  } catch (err) {
    self.postMessage({ ok: false, message: (err && err.message) || String(err) })
  }
}
