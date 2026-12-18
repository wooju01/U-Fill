"""알약 사진으로 약 찾기 (식약처 의약품 낱알식별 정보 + Qwen2.5-VL 3B).

흐름 (사용자 승인 계획):
1. 앞면(필수)·뒷면(선택) 사진에서 각인·모양·색·분할선·제형을 읽는다 (Qwen2.5-VL, 약 이름은 묻지 않음)
2. 우리 DB의 낱알식별 정보에서 후보를 찾는다 — 각인을 읽었으면 각인(pg_trgm)으로, 못 읽었으면 모양·색으로 거른다
3. 규칙(rules/pill_match)이 일치도를 매겨 5개까지 보여 준다
4. 가장 잘 맞는 약이 60점 미만이고 마지막으로 전체를 받은 지 7일이 지났으면 뒤에서 전체를 다시 받는다 (화면은 지금 결과를 바로)
낱알식별 API는 각인·모양·색으로 거르지 못해서(실측) 사진마다 부르지 않고 전체를 DB에 받아 둔다.
"""

import logging
import math
from datetime import datetime
from typing import Protocol

from app.providers.public_data.base import PillIdClient
from app.providers.vision.base import VisionProvider
from app.rules.pill_match import Look, Pill, color_set, has_imprint, imprint_key, needs_refresh, score_pill, shape_group
from app.schemas.pill import PillCandidate, PillIdentity, PillIdentifyResponse, PillLook

log = logging.getLogger(__name__)

# 화면에 보여 줄 후보 수
TOP_N = 5
# 각인 없이 모양·색으로 거를 때 가져와 점수를 매길 최대 수 (이름순 앞 100개만 보면 엉뚱한 약만 남음 — 실측)
LOOK_LIMIT = 3000
# 전체 받기 한 페이지 건수 (API 최대 500, 실측)
PAGE_ROWS = 500


class PillRepo(Protocol):
    def upsert_many(self, pills: list[PillIdentity]) -> int: ...
    def find_by_imprint(self, keys: list[str]) -> list[PillIdentity]: ...
    def find_by_look(self, shapes: set[str], colors: set[str], limit: int) -> list[PillIdentity]: ...
    def count(self) -> int: ...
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


def find_candidates(repo: PillRepo, front: PillLook, back: PillLook | None) -> tuple[list[PillCandidate], bool]:
    """(일치도 순 후보 5개, 각인 없이 모양·색으로만 찾았는지)."""
    f, b = _look(front), (_look(back) if back else None)
    if has_imprint(f, b):
        keys = list(dict.fromkeys(k for k in (imprint_key(front.imprint), imprint_key(back.imprint) if back else "") if k))
        found = repo.find_by_imprint(keys)
        no_imprint = False
    else:
        looks = [front] + ([back] if back else [])
        shape = next((lk.shape for lk in looks if lk.shape), "")
        form = next((lk.form for lk in looks if lk.form), "")
        shapes = shape_group(shape, form)
        colors = set().union(*(color_set(lk.color) for lk in looks))
        # 모양도 색도 못 읽었으면 찾을 기준이 없다
        found = repo.find_by_look(shapes, colors, LOOK_LIMIT) if shapes or colors else []
        no_imprint = True
    scored = []
    for p in found:
        m = score_pill(f, b, _pill(p))
        scored.append(PillCandidate(
            item_seq=p.item_seq, item_name=p.item_name, entp_name=p.entp_name, image_url=p.image_url, chart=p.chart,
            print_front=p.print_front, print_back=p.print_back, drug_shape=p.drug_shape,
            color_front=p.color_front, color_back=p.color_back, form_name=p.form_name,
            score=m.score, matched=list(m.matched), different=list(m.different),
        ))
    scored.sort(key=lambda c: (-c.score, c.item_name))
    return scored[:TOP_N], no_imprint


def identify_pill(
    vision: VisionProvider, repo: PillRepo, front_image: bytes, back_image: bytes | None, now: datetime,
    can_refresh: bool,
) -> PillIdentifyResponse:
    """사진을 읽고 후보를 찾는다. refreshing이면 부른 쪽(라우터)이 뒤에서 전체를 다시 받는다."""
    front = vision.read_pill(front_image)
    back = vision.read_pill(back_image) if back_image else None
    candidates, no_imprint = find_candidates(repo, front, back)
    empty = repo.count() == 0
    last = repo.last_refresh()
    days = (now - last).total_seconds() / 86400 if last else None
    top = candidates[0].score if candidates else None
    refreshing = can_refresh and needs_refresh(top, days, not no_imprint)
    return PillIdentifyResponse(
        front=front, back=back, candidates=candidates, no_imprint=no_imprint, refreshing=refreshing, empty_data=empty,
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
