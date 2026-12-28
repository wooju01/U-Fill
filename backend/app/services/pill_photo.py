"""알약 사진으로 약 찾기 (식약처 의약품 낱알식별 정보 + Qwen3.5-4B 겉모습·각인).

흐름 (사용자 결정 2026-12-22) — 화면이 세 단계를 차례로 부른다:
1. 겉모습: 앞면(필수)·뒷면(선택) 사진에서 모양·색·분할선·제형을 읽는다 (Qwen3.5-4B, 먼저 화면에 보여 줌)
2. 각인: 같은 사진에서 각인만 따로 묻는다 (Qwen3.5-4B). 사용자가 확인하고 고칠 수 있고, 못 읽었으면 직접 넣는다
3. 약 찾기(AI 없음): 각인(pg_trgm 유사도 1,000개)과 모양·색으로 고른 후보를 합쳐 규칙(rules/pill_match)이 일치도를 매겨
   5개까지 보여 준다. 읽은 각인(2글자 이상)이 들어간 약이 DB에 3개 이하면 그 약들은 각인이 맞은 것으로 본다(부분 일치,
   2026-12-28 — '쿨넥신 쿨넥신'에 '넥신', 어느 약에도 없는 글자면 앞·뒤 한 글자를 빼고 — '풀넥신' → '넥신'). 각인을 고치면 이 단계만 다시 부른다
마지막으로 전체를 받은 지 7일이 지났으면 뒤에서 전체를 다시 받는다 (점수와 상관없이, 화면은 지금 결과를 바로).
낱알식별 API는 각인·모양·색으로 거르지 못해서(실측) 사진마다 부르지 않고 전체를 DB에 받아 둔다.
"""

import logging
import math
from datetime import datetime
from typing import Protocol

from app.providers.public_data.base import PillIdClient
from app.providers.vision.base import VisionProvider
from app.rules.pill_match import (
    LOW_SCORE, PART_MIN, VARIANT_PENALTY, Look, Pill, color_set, has_imprint, imprint_key, needs_refresh, part_score, score_pill,
    shape_group, variants,
)
from app.schemas.pill import (
    PillCandidate, PillCandidatesResponse, PillIdentity, PillImprintResponse, PillLook, PillLookResponse,
)

log = logging.getLogger(__name__)

# 화면에 보여 줄 후보 수
TOP_N = 5
# 모양·색으로 거를 때 가져와 점수를 매길 최대 수 (이름순 앞 100개만 보면 엉뚱한 약만 남음 — 실측).
# 모의실험(2026-12-21)에서 6,000개로 견줬고 한 번에 약 0.15초
LOOK_LIMIT = 6000
# 각인으로 찾을 때 가져올 후보 수 (100개면 각인을 맞게 읽어도 정답이 6% 빠짐, 1,000개면 0% — 모의실험)
IMPRINT_LIMIT = 1000
# 전체 받기 한 페이지 건수 (API 최대 500, 실측)
PAGE_ROWS = 500


class PillRepo(Protocol):
    def upsert_many(self, pills: list[PillIdentity]) -> int: ...
    def find_by_imprint(self, keys: list[str], limit: int) -> list[PillIdentity]: ...
    def find_by_look(self, shapes: set[str], colors: set[str], limit: int) -> list[PillIdentity]: ...
    def count(self) -> int: ...
    def count_containing(self, key: str) -> int: ...
    def last_refresh(self) -> datetime | None: ...
    def record_refresh(self, total: int) -> None: ...


def _look(p: PillLook) -> Look:
    return Look(imprint=p.imprint, shape=p.shape, color=p.color, line=p.line, form=p.form)


def _pill(p: PillIdentity) -> Pill:
    return Pill(
        print_front=p.print_front, print_back=p.print_back, drug_shape=p.drug_shape,
        color_front=p.color_front, color_back=p.color_back, line_front=p.line_front,
        line_back=p.line_back, form_name=p.form_name,
    )


def _by_look(repo: PillRepo, front: PillLook, back: PillLook | None) -> list[PillIdentity]:
    looks = [front] + ([back] if back else [])
    shape = next((lk.shape for lk in looks if lk.shape), "")
    form = next((lk.form for lk in looks if lk.form), "")
    shapes = shape_group(shape, form)
    colors = set().union(*(color_set(lk.color) for lk in looks))
    # 모양도 색도 못 읽었으면 찾을 기준이 없다
    return repo.find_by_look(shapes, colors, LOOK_LIMIT) if shapes or colors else []


def _rare_parts(repo: PillRepo, keys: list[str]) -> dict[str, list[tuple[str, float]]]:
    """읽은 각인(2글자 이상)마다 [(드문 부분 글자, 점수)] (rules/pill_match.PART_*).

    그 글자가 들어간 약이 3개 이하면 그 글자 그대로. 어느 약에도 없으면(틀리게 읽음) 앞·뒤 한 글자를 뺀 글자로 같은 기준,
    점수는 VARIANT_PENALTY만큼 낮게 ('풀넥신' → '넥신'). 4개 이상 들어 있는 흔한 글자는 줄여 봐도 더 흔해서 보지 않는다.
    """
    found: dict[str, list[tuple[str, float]]] = {}
    for k in keys:
        if len(k) < PART_MIN:
            continue
        count = repo.count_containing(k)
        if score := part_score(count):
            found[k] = [(k, score)]
        elif count == 0:
            parts = [(v, round(s - VARIANT_PENALTY, 2)) for v in variants(k) if (s := part_score(repo.count_containing(v)))]
            if parts:
                found[k] = parts
    return found


def find_candidates(repo: PillRepo, front: PillLook, back: PillLook | None) -> tuple[list[PillCandidate], bool]:
    """(일치도 순 후보 5개, 각인 없이 모양·색으로만 찾았는지).

    각인이 있으면 각인 후보에 모양·색 후보를 섞는다 — 각인을 한 글자 틀리게 읽어도 정답이 5위 안에 남는 비율이
    30% → 50%, 한 글자 빠지면 43% → 55% (DB 약 100개 모의실험, 2026-12-21).
    """
    f, b = _look(front), (_look(back) if back else None)
    if has_imprint(f, b):
        keys = list(dict.fromkeys(k for k in (imprint_key(front.imprint), imprint_key(back.imprint) if back else "") if k))
        rare = _rare_parts(repo, keys)
        # 앞·뒤 한 글자를 뺀 드문 글자로 찾은 약도 후보에 (읽은 글자 그대로는 비슷한 글자에 걸리지 않을 수 있음)
        parts = [part for k in keys for part, _ in rare.get(k, []) if part != k]
        found = repo.find_by_imprint(list(dict.fromkeys(keys + parts)), IMPRINT_LIMIT)
        seen = {p.item_seq for p in found}
        found += [p for p in _by_look(repo, front, back) if p.item_seq not in seen]
        no_imprint = False
    else:
        rare = {}
        found = _by_look(repo, front, back)
        no_imprint = True
    scored = []
    for p in found:
        m = score_pill(f, b, _pill(p), rare)
        scored.append(PillCandidate(
            item_seq=p.item_seq, item_name=p.item_name, entp_name=p.entp_name, image_url=p.image_url, chart=p.chart,
            print_front=p.print_front, print_back=p.print_back, drug_shape=p.drug_shape,
            color_front=p.color_front, color_back=p.color_back, form_name=p.form_name,
            score=m.score, matched=list(m.matched), different=list(m.different),
        ))
    scored.sort(key=lambda c: (-c.score, c.item_name))
    return scored[:TOP_N], no_imprint


def read_look(vision: VisionProvider, front_image: bytes, back_image: bytes | None) -> PillLookResponse:
    """① 겉모습 (Qwen3.5-4B). 앞면·뒷면을 이어서 읽어 모델을 한 번만 올린다."""
    front, lit_front = vision.read_look(front_image)
    back, lit_back = vision.read_look(back_image) if back_image else (None, False)
    return PillLookResponse(front=front, back=back, brightened=lit_front or lit_back)


def read_imprint(
    vision: VisionProvider, front_image: bytes, back_image: bytes | None,
    front_turned: bool = False, back_turned: bool = False,
) -> PillImprintResponse:
    """② 각인 (Qwen3.5-4B, ①과 같은 모델이라 바꿔 올리지 않음). 세워 보낸 면은 못 읽으면 뒤집어 한 번 더 읽는다."""
    front = vision.read_imprint(front_image, front_turned)
    back = vision.read_imprint(back_image, back_turned) if back_image else None
    return PillImprintResponse(front=front, back=back)


def search(repo: PillRepo, front: PillLook, back: PillLook | None, now: datetime, can_refresh: bool) -> PillCandidatesResponse:
    """③ 약 찾기 (AI 없음). refreshing이면 부른 쪽(라우터)이 뒤에서 전체를 다시 받는다."""
    candidates, no_imprint = find_candidates(repo, front, back)
    last = repo.last_refresh()
    days = (now - last).total_seconds() / 86400 if last else None
    top = candidates[0].score if candidates else 0
    return PillCandidatesResponse(
        candidates=candidates, no_imprint=no_imprint, low_score=top < LOW_SCORE,
        refreshing=can_refresh and needs_refresh(days), empty_data=repo.count() == 0,
    )


def refresh_all(client: PillIdClient, repo: PillRepo, rows: int = PAGE_ROWS, start_page: int = 1) -> int:
    """낱알식별 정보를 전체로 받아 품목일련번호로 겹치지 않게 저장한다 (멈추면 start_page로 이어서). 저장한 건수."""
    total, first = client.fetch_page(start_page, rows)
    saved = repo.upsert_many(first)
    pages = math.ceil(total / rows) if total else 0
    for page in range(start_page + 1, pages + 1):
        _, pills = client.fetch_page(page, rows)
        saved += repo.upsert_many(pills)
        log.info("낱알식별 정보 받는 중: %d/%d쪽 (%d건)", page, pages, saved)
    repo.record_refresh(total)
    log.info("낱알식별 정보 전체 받기 끝: %d건 (식약처 전체 %d건)", saved, total)
    return saved
