// 심평원 내 진료정보 열람 PDF 파싱 워커. 무거운 작업이라 메인 스레드와 분리한다.
// 파일·생년월일은 이 워커 안에서만 쓰고 서버로 보내지 않는다.
import * as pdfjsLib from 'pdfjs-dist'
import PdfWorker from 'pdfjs-dist/build/pdf.worker.min.mjs?worker'
import {
  DOSE_PDF_FIELDS,
  DOSE_PDF_TITLE,
  MAX_ROWS,
  VISIT_PDF_FIELDS,
  VISIT_PDF_TITLE,
  assertBirthdate,
} from './hiraFormat.js'

pdfjsLib.GlobalWorkerOptions.workerPort = new PdfWorker()

// 같은 줄 묶음 허용 오차 (PDF 좌표, y가 위로 커진다). 감싼 줄은 ±10 안에, 행 간격은 50 이상이다
const LINE_Y_TOL = 20
const HEADER_Y_TOL = 14
// 헤더 낱말끼리 묶는 x 허용 오차. 이웃 컬럼끼리는 45 이상 벌어져 있다
const HEADER_X_TOL = 25

// 컬럼 확인용 키워드 (공백 제거 후 포함 검사). 순번(0번)은 따로 본다
const DOSE_COLUMN_KEYS = [
  ['진료시작일'],
  ['병·의원'],
  ['처방', '조제'],
  ['약품명'],
  ['성분명'],
  ['1회', '투약량'],
  ['1일', '투여횟수'],
  ['총', '투약일수'],
]
const VISIT_COLUMN_KEYS = [
  ['진료시작일'],
  ['병·의원'],
  ['입원', '외래'],
  ['주상병'],
  ['주상병명'],
  ['내원', '일수'],
  ['총진료비', '총 진료비'],
  ['혜택'],
  ['내가낸', '의료비'],
]
// 여러 줄이 섞여도 되는 컬럼 (순번 포함 인덱스). 나머지는 한 줄에 하나만 둔다.
// 투약: 2 기관, 4 약품명, 5 성분명 / 진료: 2 기관(+진단과), 5 주상병명
const DOSE_TEXT_COLS = new Set([2, 4, 5])
const VISIT_TEXT_COLS = new Set([2, 5])

const norm = (s) => String(s ?? '').replace(/\s+/g, '')

function shortError(e) {
  return String((e && e.message) || e || '알 수 없음').split('\n')[0].slice(0, 120)
}

// 비밀번호 오류는 pdfjs가 PasswordException(이름)으로 알린다
function isPasswordError(e) {
  return e && (e.name === 'PasswordException' || /password/i.test(e.message || ''))
}

// x좌표가 가까운 헤더 낱말을 묶어 컬럼 기준점(x 평균)을 만든다
function clusterHeaderX(items) {
  const xs = [...items].sort((a, b) => a.x - b.x)
  const groups = []
  for (const it of xs) {
    const last = groups[groups.length - 1]
    if (last && it.x - last.maxX <= HEADER_X_TOL) {
      last.items.push(it)
      last.maxX = Math.max(last.maxX, it.x)
    } else {
      groups.push({ items: [it], maxX: it.x })
    }
  }
  return groups.map((g) => ({
    x: g.items.reduce((s, i) => s + i.x, 0) / g.items.length,
    text: norm(g.items.map((i) => i.str).join('')),
  }))
}

function checkColumns(anchors, keys, title) {
  if (anchors.length !== keys.length + 1) {
    throw new Error(`표 형식이 다릅니다 (${title} 표에 열이 ${anchors.length}개 보입니다). 심평원 PDF 그대로 올려주세요.`)
  }
  anchors.slice(1).forEach((a, i) => {
    if (!keys[i].some((k) => a.text.includes(norm(k)))) {
      throw new Error(`표 형식이 다릅니다 (${title} 표 ${i + 2}번째 열이 어색합니다). 심평원 PDF 그대로 올려주세요.`)
    }
  })
}

// 같은 글줄을 y로 묶는다 (위에서부터). 낱말 사이 큰 틈은 열 나눔이 아니라 줄바꿈일 수 있어 여기서 나누지 않는다
function clusterLines(items) {
  const ys = [...items].sort((a, b) => b.y - a.y)
  const lines = []
  for (const it of ys) {
    const last = lines[lines.length - 1]
    if (last && Math.abs(last.y - it.y) <= LINE_Y_TOL) {
      last.items.push(it)
      last.y = (last.y + it.y) / 2
    } else {
      lines.push({ y: it.y, items: [it] })
    }
  }
  return lines
}

// 한 행 안에서 각 낱말을 가장 가까운 컬럼에 둔다.
// 한 줄에 하나인 컬럼에 낱말이 겹치면 가까운 쪽을 남기고 먼 쪽을 다음 후보로 옮긴다 (최대 10번)
function assignColumns(rowItems, anchors, textCols) {
  const ranked = rowItems.map((it) => ({
    it,
    order: anchors.map((a, i) => [Math.abs(it.x - a.x), i]).sort((a, b) => a[0] - b[0]),
    rank: 0,
  }))
  for (let pass = 0; pass < 10; pass++) {
    const byCol = new Map()
    for (const r of ranked) {
      const col = r.order[Math.min(r.rank, r.order.length - 1)][1]
      if (!byCol.has(col)) byCol.set(col, [])
      byCol.get(col).push(r)
    }
    let moved = false
    for (const [col, rs] of byCol) {
      if (textCols.has(col) || rs.length < 2) continue
      rs.sort((a, b) => a.order[a.rank][0] - b.order[b.rank][0])
      for (const loser of rs.slice(1)) {
        if (loser.rank < loser.order.length - 1) {
          loser.rank++
          moved = true
        }
      }
    }
    if (!moved) break
  }
  const cols = anchors.map(() => [])
  for (const r of ranked) {
    cols[r.order[Math.min(r.rank, r.order.length - 1)][1]].push(r.it)
  }
  return cols
}

// 이어 붙일 때 낱말 사이를 띄울지 말지 정한다.
// 한글끼리 닿거나 영어 단어 끝 한 글자가 다음 줄로 넘어갔으면 붙이고, 나머지는 띄운다
function smartGap(prev, next) {
  if (!prev) return ''
  if (/[가-힣]$/.test(prev) || /^[가-힣]/.test(next)) return ''
  if (/^[a-z]($| )/.test(next)) return ''
  return ' '
}

// 낱말들을 줄 단위로 묶는다 (위→아래, 줄 안은 왼→오른쪽). baseline 흔들림(±5)을 흡수한다
function groupVisualLines(items) {
  const sorted = [...items].filter((it) => it.str.trim()).sort((a, b) => b.y - a.y || a.x - b.x)
  const lines = []
  for (const it of sorted) {
    const last = lines[lines.length - 1]
    if (last && Math.abs(last.y - it.y) <= 6) {
      last.items.push(it)
      last.y = (last.y * (last.items.length - 1) + it.y) / last.items.length
    } else {
      lines.push({ y: it.y, items: [it] })
    }
  }
  for (const line of lines) line.items.sort((a, b) => a.x - b.x)
  return lines
}

// 한 컬럼 낱말들을 위→아래, 왼→오른쪽으로 읽어 합친다
function joinColumn(items) {
  let out = ''
  for (const line of groupVisualLines(items)) {
    for (const it of line.items) {
      out += smartGap(out, it.str.trimStart()) + it.str
    }
  }
  return out.replace(/\s+/g, ' ').trim()
}

// '기관 진료과' 한 칸을 기관과 진료과로 나눈다. 같은 줄에서 낱말 사이가 넓게 벌어지면(칸 안 띄어쓰기)
// 거기서 나누고, 한 낱말 안에 띄어쓰기가 있으면 첫 낱말을 기관으로 본다. 줄바꿈으로 이어진 글자는 붙인다
function splitInstitution(cell) {
  const tokens = []
  let cur = ''
  const push = () => {
    if (cur.trim()) tokens.push(cur.replace(/\s+/g, ' ').trim())
    cur = ''
  }
  for (const line of groupVisualLines(cell)) {
    let curEnd = -Infinity
    for (const it of line.items) {
      // 같은 낱말이 끊긴 간격(0~4px)과 기관·진료과 사이 띄어쓰기(실측 9px 이상)를 가른다
      if (cur !== '' && it.x - curEnd > 6) push()
      cur += smartGap(cur, it.str.trimStart()) + it.str
      curEnd = it.x + (it.width || 0)
    }
  }
  push()
  const flat = []
  for (const t of tokens) flat.push(...t.split(' ').filter(Boolean))
  if (!flat.length) return { institution: '', department: '' }
  return { institution: flat[0], department: flat.slice(1).join('') }
}

function buildDoseRow(cols) {
  const get = (i) => joinColumn(cols[i])
  const date = norm(get(1)).replace(/-/g, '')
  return {
    dispense_date: date,
    institution: get(2),
    origin: get(3),
    product_name: get(4),
    ingredient_text: get(5),
    dose_once: norm(get(6)),
    doses_daily: norm(get(7)),
    days_total: norm(get(8)),
  }
}

function buildVisitRow(cols) {
  const get = (i) => joinColumn(cols[i])
  const date = norm(get(1)).replace(/-/g, '')
  const { institution, department } = splitInstitution(cols[2])
  return {
    visit_date: date,
    institution,
    department,
    visit_type: get(3),
    disease_code: norm(get(4)),
    disease_name: get(5),
    visit_days: norm(get(6)),
    total_cost: get(7),
    benefit_amount: get(8),
    self_cost: get(9),
  }
}

// 유효한 날짜(YYYYMMDD 8자리)인지 본다. 아니면 표가 아닌 줄로 보고 건너뛴다
function isDateRow(row, key) {
  return /^\d{8}$/.test(row[key])
}

async function parsePdfPage(page) {
  const content = await page.getTextContent()
  const items = content.items
    .filter((it) => it.str && it.str.trim())
    .map((it) => ({ str: it.str, x: it.transform[4], y: it.transform[5], width: it.width || 0 }))
  if (!items.length) return null
  const fullText = norm(items.map((i) => i.str).join(''))
  const isDose = fullText.includes(norm(DOSE_PDF_TITLE))
  const isVisit = fullText.includes(norm(VISIT_PDF_TITLE))
  if (!isDose && !isVisit) return null
  const title = isDose ? DOSE_PDF_TITLE : VISIT_PDF_TITLE

  const seqAt = items.find((it) => norm(it.str) === '순번')
  if (!seqAt) throw new Error(`표 머리글을 찾지 못했습니다 (${title}). 심평원 PDF 그대로 올려주세요.`)
  const headerItems = items.filter((it) => Math.abs(it.y - seqAt.y) <= HEADER_Y_TOL)
  const anchors = clusterHeaderX(headerItems)
  const headerText = anchors.map((a) => a.text).join('')
  // 상병이 진료의 핵심이라, 진료 표에 주상병 칸이 통째로 없으면 읽지 않고 막는다
  if (isVisit && !headerText.includes('주상병')) {
    throw new Error('상병 항목이 없는 진료 표입니다. 상병이 표시된 PDF로 다시 내려받아 올려주세요.')
  }
  const keys = isDose ? DOSE_COLUMN_KEYS : VISIT_COLUMN_KEYS
  const textCols = isDose ? DOSE_TEXT_COLS : VISIT_TEXT_COLS
  checkColumns(anchors, keys, title)

  // 머리글보다 아래 줄만 표 본문이다. 순번이 있는 줄이 행 시작, 없는 줄은 가까운 행에 붙는다
  const bodyItems = items.filter((it) => it.y < seqAt.y - HEADER_Y_TOL)
  const lines = clusterLines(bodyItems)
  const mid01 = (anchors[0].x + anchors[1].x) / 2
  const seeds = []
  const orphans = []
  for (const line of lines) {
    // 쪽번호·잔여 표시(낱말 3개 미만)는 표가 아니니 조용히 버린다
    if (line.items.length < 3) continue
    const seq = line.items.find((it) => /^\d+$/.test(norm(it.str)) && it.x < mid01)
    if (seq) seeds.push({ y: line.y, items: [...line.items] })
    else orphans.push(line)
  }
  if (!seeds.length) throw new Error(`표 본문을 찾지 못했습니다 (${title}). 심평원 PDF 그대로 올려주세요.`)
  for (const orphan of orphans) {
    let best = seeds[0]
    for (const s of seeds) {
      if (Math.abs(s.y - orphan.y) < Math.abs(best.y - orphan.y)) best = s
    }
    best.items.push(...orphan.items)
  }
  seeds.sort((a, b) => b.y - a.y)

  const rows = []
  let skipped = 0
  for (const seed of seeds) {
    const cols = assignColumns(seed.items, anchors, textCols)
    const row = isDose ? buildDoseRow(cols) : buildVisitRow(cols)
    const key = isDose ? 'dispense_date' : 'visit_date'
    if (!isDateRow(row, key)) {
      skipped++
      continue
    }
    rows.push(row)
  }
  return { isDose, rows, skipped }
}

export async function parseHiraPdf(bytes, birthdate) {
  assertBirthdate(birthdate)
  let doc
  try {
    doc = await pdfjsLib.getDocument({ data: bytes, password: birthdate.trim() }).promise
  } catch (e) {
    if (isPasswordError(e)) {
      throw new Error(`파일을 열 수 없습니다. 생년월일 8자리를 확인하세요. (기술정보: ${shortError(e)})`)
    }
    throw new Error(`파일을 읽을 수 없습니다 (${shortError(e)}). 심평원 PDF 그대로 올려주세요.`)
  }
  try {
    const doses = []
    const visits = []
    let skipped = 0
    for (let p = 1; p <= doc.numPages; p++) {
      const parsed = await parsePdfPage(await doc.getPage(p))
      if (!parsed) continue
      if (parsed.isDose) doses.push(...parsed.rows)
      else visits.push(...parsed.rows)
      skipped += parsed.skipped
    }
    if (!doses.length && !visits.length) {
      throw new Error('약 정보 표를 찾지 못했습니다. 심평원 내 진료정보 열람 PDF 그대로 올려주세요.')
    }
    const total = doses.length + visits.length
    if (total > MAX_ROWS) {
      throw new Error(`행이 너무 많습니다 (${total}행, 최대 ${MAX_ROWS}행). 기간을 나눠 내려받아 올려주세요.`)
    }
    return { doses, visits, skipped }
  } finally {
    // 빌드에 따라 destroy가 없을 수 있어 확인하고 닫는다
    if (doc && typeof doc.destroy === 'function') await doc.destroy()
  }
}

// 워커 진입점. 버퍼는 전송받아 복사 없이 쓴다.
self.onmessage = async (e) => {
  const { bytes, birthdate } = e.data
  try {
    const data = await parseHiraPdf(new Uint8Array(bytes), birthdate)
    self.postMessage({ ok: true, ...data })
  } catch (err) {
    self.postMessage({ ok: false, message: (err && err.message) || String(err) })
  }
}

