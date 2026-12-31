"""F06 임베딩 기반 통합 검색 (RAG)."""

import logging
import re
from collections.abc import Callable, Iterator
from typing import Literal

from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import LLMProvider
from app.providers.public_data.animal_csv import SOURCE as ANIMAL_SOURCE
from app.providers.public_data.dur import SOURCE as DUR_SOURCE
from app.core.exceptions import AppError, error_stage
from app.rag.retriever import Retriever
from app.rules.animal_query import parse_animal_query
from app.rules.search_phrases import phrase_words
from app.rules.symptoms import SYMPTOMS
from app.services.drug_loader import looks_like_product_name
from app.schemas.drugs import DrugKind
from app.schemas.search import SearchHit, SearchResponse

logger = logging.getLogger(__name__)

_SYSTEM = "검색된 약 정보만 근거로, 의학적 판단 없이 2문장 이내로 설명하라."


def unified_search(
    embedder: EmbeddingProvider,
    retriever: Retriever,
    llm: LLMProvider,
    query: str,
    kind: DrugKind | None,
    top_k: int = 5,
    load_by_name: Callable[[str, DrugKind | None], int] | None = None,
) -> SearchResponse:
    """kind: human/animal로 좁혀 검색 (None이면 전체).

    load_by_name: 검색어를 공공 API에서 실시간으로 찾아 새 약을 저장하는 함수 (새로 저장한 건수를 돌려줌).
    """
    with error_stage("검색어 이해(임베딩)"):
        vector = embedder.embed([query])[0]
    hits = retriever.search(query, vector, kind, top_k)
    _log_semantic_scores(hits, kind)
    # 공공 API에서 같은 이름의 약을 더 받아 온다 (DB에 일부만 있어도 나머지를 채움).
    # 언제 실제로 API를 부를지(제품명처럼 보이는지, 이미 찾아본 이름인지)는 load_by_name이 정한다.
    if load_by_name and load_by_name(query, kind) > 0:
        hits = retriever.search(query, vector, kind, top_k)
    hits = _only_exact_if_any(hits)
    return SearchResponse(query=query, answer=_answer(llm, query, hits), hits=hits)


def _log_semantic_scores(hits: list[SearchHit], kind: DrugKind | None) -> None:
    """의미 검색 코사인 점수를 로그에 남긴다 (실제 사용에서 점수가 어떻게 나오는지 보려고).

    검색어는 개인 건강 정보일 수 있어 남기지 않고 점수·개수·대상만. 측정 질문 세트는 scripts/embed_eval.py.
    """
    scores = [h.score for h in hits if h.match == "semantic"]
    if scores:
        logger.info(
            "의미 검색 점수: 대상 %s · 결과 %d개 · 1등 %.3f · 평균 %.3f · 꼴찌 %.3f",
            kind or "전체", len(scores), scores[0], sum(scores) / len(scores), scores[-1],
        )


def _only_exact_if_any(hits: list[SearchHit]) -> list[SearchHit]:
    """제품명 검색이면(이름에 검색어가 그대로 들어간 약이 있으면) 그 약들만 보여 준다.

    의미 검색 결과로 빈자리를 채우면 '콜대원'에 상관없는 약이 섞인다.
    """
    exact = [h for h in hits if h.match == "name" and h.score >= 1.0]
    return exact or hits


def _answer(llm: LLMProvider, query: str, hits: list[SearchHit]) -> str:
    if not hits:
        return "관련 정보를 찾지 못했습니다."
    context = " / ".join(h.snippet for h in hits)
    with error_stage("검색 AI 설명"):
        return llm.generate(_SYSTEM, f"질문: {query}\n근거: {context}")


# 증상 표현 뒤에 붙는 말 ('속쓰'+'림', '가려'+'워요', '두통'+'약', '불면'+'증')
_SYMPTOM_TAIL = re.compile(r"(?:약|증상|증|림|려|릴때|워|움|힘|음|함|해|했어|어|요)*")


def is_symptom_word(query: str) -> bool:
    """띄어쓰기 없는 검색어가 증상 표현뿐인지 ('속쓰림', '머리아파', '두통약').

    다른 글자가 남으면('두통싹정') 약 이름일 수 있어 아니다 — 약 이름 검색은 그대로 제품명으로 찾는다.
    """
    q = query.strip()
    rest = q
    for pattern, _ in SYMPTOMS:
        rest = pattern.sub(" ", rest)
    return rest != q and all(_SYMPTOM_TAIL.fullmatch(part) for part in rest.split())


# 병 이름 뒤에 붙는 말 ('고혈압'+'약', '골다공증'+'치료제')
_DISEASE_TAIL = re.compile(r"(?:치료제|치료약|약)$")


def _efficacy_word(retriever: Retriever, query: str) -> str | None:
    """띄어쓰기 없는 검색어가 저장된 사람 약의 효능 글에 나오는 말이면 그 말 ('심근경색', '고혈압약' → '고혈압').

    증상 목록에 없는 병 이름을 찾기 위한 것. 두 글자부터 본다.
    """
    q = query.strip()
    if not looks_like_product_name(q):
        return None
    word = _DISEASE_TAIL.sub("", q)
    return word if len(word) >= 2 and retriever.is_efficacy_word(word) else None


def _symptom_words(query: str) -> list[str]:
    """증상 낱말 검색어를 설명서의 말로 ('머리아파' → ['두통'])."""
    return list(dict.fromkeys(term for pattern, term in SYMPTOMS if pattern.search(query)))


def _has_dur_only(hits: list[SearchHit]) -> bool:
    """미리보기가 DUR에서 온 사람 약이 있는지 (e약은요·허가정보가 있으면 그 '효능'이 미리보기가 된다)."""
    return any(h.kind == "human" and h.source == DUR_SOURCE for h in hits)


# 아직 답이 오지 않은 API (화면은 넘어가고, 뒤에서 기다리며 실패하면 한 번 더 시도한다)
LATE = "late"
# API 하나의 결과: (출처 이름, 검색 결과). 결과가 LATE면 답이 늦음, None이면 다시 시도까지 실패
ApiResult = tuple[str, list[SearchHit] | Literal["late"] | None]


def _api_warning(source: str, found: Literal["late"] | None) -> dict:
    """늦거나 실패한 API의 화면 안내. 뒤에서도 못 받을 수 있으니 '다시 검색하면 나온다'고 약속하지 않는다."""
    if found == LATE:
        message = f"{source} 서버의 답이 늦어지고 있어요. 조금 더 기다려 보고, 실패하면 한 번 더 시도할게요. 약을 찾으면 다음 검색부터 보여요."
    else:
        message = f"{source}에서 한 번 더 시도했지만 답을 받지 못했어요."
    return {"type": "warning", "source": source, "message": message}


# 동물용 약 자료(검역본부 허가 현황)에는 효능·대상 동물 칸이 없다
ANIMAL_NO_EFFICACY = (
    "동물용 약 자료에는 어떤 병에 쓰는지(효능)와 대상 동물이 따로 적혀 있지 않아서, "
    "제품명이나 성분에 검색어가 적힌 약만 찾을 수 있어요. 성분으로 찾을 때는 동물 이름을 빼고 검색해 보세요. 증상에 맞는 약은 동물병원에서 확인해 주세요."
)
ANIMAL_BY_CLASS = (
    "약 종류 이름은 대표 성분으로 찾은 결과예요. 자료에 약 종류가 적혀 있지 않아서 목록에 없는 성분의 약은 빠질 수 있어요. "
    "어떤 약을 쓸지는 수의사와 상담하세요."
)
# 문장 검색에서 오타로 볼 만큼 제품명이 비슷한 기준. '고양이 구내염'은 '고양이'만 같아도 0.5가 나온다
_ANIMAL_NAME_SIMILARITY = 0.65


def _animal_stream(
    retriever: Retriever, query: str, top_k: int, api_search: Callable[..., Iterator[ApiResult]] | None
) -> Iterator[dict]:
    """동물용 약 검색. 효능 글이 없어 의미 검색을 하면 상관없는 약이 나오므로 제품명·성분에 적힌 글자로만 찾는다.

    제품명이 맞는 약 → 성분에 적힌 약·약 종류('항생제')의 성분이 든 약 → (한 낱말이면) 공공 API → 비슷한 제품명(오타).
    """
    parsed = parse_animal_query(query)
    one_word = looks_like_product_name(query)
    named = [h for h in retriever.search_by_name(query, "animal", top_k) if h.score >= 1.0]
    seen = {h.drug_id for h in named}
    written = [h for h in retriever.search_animal_words(parsed, top_k) if h.drug_id not in seen]
    hits = (named + written)[:top_k]
    if hits:
        yield {"type": "hits", "stage": "db", "hits": hits}
        if parsed.classes:
            message = ANIMAL_BY_CLASS
            if len(hits) >= top_k:
                message = f"맞는 약이 많아 {top_k}개까지만 보여 드려요. 성분 이름으로 검색하면 더 좁혀 볼 수 있어요. " + message
            yield {"type": "warning", "source": ANIMAL_SOURCE, "message": message}
        elif not named and not one_word:
            yield {"type": "warning", "source": ANIMAL_SOURCE, "message": ANIMAL_NO_EFFICACY}
        return
    if api_search and not parsed.classes:
        for source, found in api_search(query, "animal"):
            if found is None or found == LATE:
                yield _api_warning(source, found)
                continue
            hits += found
            yield {"type": "hits", "stage": "api", "source": source, "hits": found}
    if not hits:
        least = 0.0 if one_word else _ANIMAL_NAME_SIMILARITY
        hits = [h for h in retriever.search_by_name(query, "animal", top_k) if h.score >= least]
        yield {"type": "hits", "stage": "semantic", "hits": hits}
        if not hits or not one_word:
            yield {"type": "warning", "source": ANIMAL_SOURCE, "message": ANIMAL_NO_EFFICACY}


def unified_search_stream(
    embedder: EmbeddingProvider,
    retriever: Retriever,
    query: str,
    kind: DrugKind | None,
    top_k: int,
    api_search: Callable[..., Iterator[ApiResult]] | None,
) -> Iterator[dict]:
    """저장된 정보에서 먼저 찾고, 없을 때만 공공 API를 불러 응답이 올 때마다 바로 돌려준다.

    이벤트(dict):
      {"type": "hits", "stage": "db", "hits": [...]}       저장된 정보에 제품명이 그대로 맞는 약이 있을 때
                                                           (DUR 정보만 있는 약이 있으면 허가정보로 채운 뒤 한 번 더 보냄 — 앞 결과를 바꿈)
      {"type": "hits", "stage": "api", "source": "식약처 e약은요", "hits": [...]}  API 하나의 결과 (앞 결과 뒤에 붙임)
      {"type": "hits", "stage": "word", "hits": [...]}      증상·병 이름이 효능 글에 그대로 적힌 약 (AI 서버를 기다리지 않고 바로)
      {"type": "hits", "stage": "semantic", "hits": [...]}  API에서 못 찾았거나 늦을 때만: 제품명이면 비슷한 이름(오타 허용), 문장이면 의미 검색
                                                           (word 결과가 있었으면 그 뒤에 이어 붙인 전체 목록 — 앞 결과를 바꿈)
      {"type": "warning", "source": ..., "message": ...}   API 하나가 늦거나(10초, 뒤에서 계속) 다시 시도까지 실패함.
                                                           동물용 약은 효능 자료가 없다는 안내·약 종류를 성분으로 찾았다는 안내
      {"type": "error", "code": ..., "message": ...}       실패한 단계 (앞서 보낸 결과는 그대로 둠)
      {"type": "done"}
    문장 검색(띄어쓰기 있는 검색어)과 증상 낱말('속쓰림')·효능 글에 나오는 병 이름('심근경색')·돌려 말한 증상(rules/search_phrases)은 제품명 API로 찾을 수 없어 저장된 정보에서 바로 찾는다.
    의미 검색의 임베딩은 AI 서버를 쓰므로 AI 채팅이 답을 쓰는 동안 몇 분씩 기다릴 수 있다. 그래서 글에 적힌 약(word)을 먼저 보낸다.
    AI 설명은 만들지 않는다: 약 50개의 글을 채팅 모델에 넘기면 2분쯤 걸리고, 그동안 다음 검색의 임베딩이 AI 서버에서 기다린다.
    """
    hits: list[SearchHit] = []
    try:
        if kind == "animal":
            yield from _animal_stream(retriever, query, top_k, api_search)
            yield {"type": "done"}
            return
        # 1) 저장된 정보에서 제품명이 그대로 맞는 약을 먼저 찾는다 (임베딩 없이, 바로). 있으면 이름을 새로 찾지 않는다
        saved = [h for h in retriever.search_by_name(query, kind, top_k) if h.score >= 1.0]
        if saved:
            yield {"type": "hits", "stage": "db", "hits": saved}
            if api_search and _has_dur_only(saved):
                # DUR만 있는 약은 약효 분류·성분뿐이라 허가정보를 찾아 채운다. 실패·지연이면 안내만 하고 먼저 보여 준 결과 그대로
                filled = False
                for source, found in api_search(query, kind, permit_only=True):
                    if found is None or found == LATE:
                        yield _api_warning(source, found)
                    elif found:
                        filled = True
                if filled:
                    saved = [h for h in retriever.search_by_name(query, kind, top_k) if h.score >= 1.0] or saved
                    yield {"type": "hits", "stage": "db", "hits": saved}
            yield {"type": "done"}
            return
        # 2) 저장된 정보에 없으면 공공 API를 부른다. 증상·병 이름은 약 이름이 아니라서 부르지 않는다
        symptom = is_symptom_word(query)
        disease = _efficacy_word(retriever, query) if not symptom else None
        # 돌려 말한 증상 문장('차만 타면 속이 울렁거려요' → 멀미)
        phrase = phrase_words(query) if not symptom and not disease else []
        if api_search and not symptom and not disease and not phrase:
            for source, found in api_search(query, kind):
                if found is None or found == LATE:
                    # 그 API가 실패했거나 응답이 늦어 건너뜀 (나머지 결과는 그대로)
                    yield _api_warning(source, found)
                    continue
                hits += found
                yield {"type": "hits", "stage": "api", "source": source, "hits": found}
        if not hits:
            # API에서 못 찾았거나 늦으면 저장된 정보에서 찾는다.
            # 제품명 검색(띄어쓰기 없는 짧은 단어)은 이름이 비슷한 약(오타 허용)만 — 의미 검색은 제품명에 엉뚱한 약을 낸다.
            # 문장과 증상·병 이름만 의미 검색.
            if looks_like_product_name(query) and not symptom and not disease and not phrase:
                hits = retriever.search_by_name(query, kind, top_k)
            else:
                words = [disease] if disease else _symptom_words(query) if symptom else phrase
                written = retriever.search_by_efficacy_words(words, top_k) if words else []
                if written:
                    yield {"type": "hits", "stage": "word", "hits": written}
                if len(written) >= top_k:
                    # 자리가 다 찼으면 의미 검색(AI 서버)이 필요 없다
                    yield {"type": "done"}
                    return
                with error_stage("검색어 이해(임베딩)"):
                    # 돌려 말한 문장은 남은 자리도 바꾼 낱말로 찾는다 (문장 그대로면 '속'이 든 감기약이 뒤에 붙는다)
                    vector = embedder.embed([" ".join(phrase) or query])[0]
                seen = {h.drug_id for h in written}
                hits = retriever.search(query, vector, kind, top_k + len(seen))
                if written:
                    # 남은 자리는 뜻이 가까운 약으로. 이름만 비슷한 약('아토피' → '아토미겔')은 뺀다
                    hits = written + [h for h in hits if h.match == "semantic" and h.drug_id not in seen]
                hits = hits[:top_k]
                _log_semantic_scores(hits, kind)
            yield {"type": "hits", "stage": "semantic", "hits": hits}
    except AppError as e:
        yield {"type": "error", "code": e.code, "message": e.message}
    yield {"type": "done"}
