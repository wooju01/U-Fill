"""F06 임베딩 기반 통합 검색 (RAG)."""

import logging
import re
from collections.abc import Callable, Iterator

from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import LLMProvider
from app.providers.public_data.dur import SOURCE as DUR_SOURCE
from app.core.exceptions import AppError, error_stage
from app.rag.retriever import Retriever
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


def _has_dur_only(hits: list[SearchHit]) -> bool:
    """미리보기가 DUR에서 온 사람 약이 있는지 (e약은요·허가정보가 있으면 그 '효능'이 미리보기가 된다)."""
    return any(h.kind == "human" and h.source == DUR_SOURCE for h in hits)


# API 하나의 결과: (출처 이름, 검색 결과). 결과가 None이면 그 API는 실패·지연으로 건너뜀
ApiResult = tuple[str, list[SearchHit] | None]


def unified_search_stream(
    embedder: EmbeddingProvider,
    retriever: Retriever,
    llm: LLMProvider,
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
      {"type": "hits", "stage": "semantic", "hits": [...]}  API에서 못 찾았거나 늦을 때만: 제품명이면 비슷한 이름(오타 허용), 문장이면 의미 검색
      {"type": "answer", "answer": "..."}
      {"type": "warning", "source": ..., "message": ...}   API 하나가 실패·지연(10초)으로 건너뜀
      {"type": "error", "code": ..., "message": ...}       실패한 단계 (앞서 보낸 결과는 그대로 둠)
      {"type": "done"}
    문장 검색(띄어쓰기 있는 검색어)과 증상 낱말('속쓰림')은 제품명 API로 찾을 수 없어 바로 의미 검색으로 간다.
    """
    hits: list[SearchHit] = []
    try:
        # 1) 저장된 정보에서 제품명이 그대로 맞는 약을 먼저 찾는다 (임베딩 없이, 바로). 있으면 이름을 새로 찾지 않는다
        saved = [h for h in retriever.search_by_name(query, kind, top_k) if h.score >= 1.0]
        if saved:
            yield {"type": "hits", "stage": "db", "hits": saved}
            if api_search and _has_dur_only(saved):
                # DUR만 있는 약은 약효 분류·성분뿐이라 허가정보를 찾아 채운다. 실패·지연이면 먼저 보여 준 결과 그대로
                if any(found for _, found in api_search(query, kind, permit_only=True)):
                    saved = [h for h in retriever.search_by_name(query, kind, top_k) if h.score >= 1.0] or saved
                    yield {"type": "hits", "stage": "db", "hits": saved}
            yield {"type": "answer", "answer": _answer(llm, query, saved)}
            yield {"type": "done"}
            return
        # 2) 저장된 정보에 없으면 공공 API를 부른다. 증상 낱말은 약 이름이 아니라서 부르지 않는다
        #    (동물용 약은 효능 글이 없어 증상으로 찾을 수 없다 → 예전처럼 제품명으로만)
        symptom = kind != "animal" and is_symptom_word(query)
        if api_search and not symptom:
            for source, found in api_search(query, kind):
                if found is None:
                    # 그 API가 실패했거나 응답이 늦어 건너뜀 (나머지 결과는 그대로)
                    yield {"type": "warning", "source": source, "message": f"{source} 응답이 늦어 화면에는 빼고, 뒤에서 계속 받아 저장합니다. 잠시 뒤 다시 검색하면 나옵니다."}
                    continue
                hits += found
                yield {"type": "hits", "stage": "api", "source": source, "hits": found}
        if not hits:
            # API에서 못 찾았거나 늦으면 저장된 정보에서 찾는다.
            # 제품명 검색(띄어쓰기 없는 짧은 단어)은 이름이 비슷한 약(오타 허용)만 — 의미 검색은 제품명에 엉뚱한 약을 낸다.
            # 문장과 증상 낱말만 의미 검색.
            if looks_like_product_name(query) and not symptom:
                hits = retriever.search_by_name(query, kind, top_k)
            else:
                with error_stage("검색어 이해(임베딩)"):
                    vector = embedder.embed([query])[0]
                hits = retriever.search(query, vector, kind, top_k)
                _log_semantic_scores(hits, kind)
            yield {"type": "hits", "stage": "semantic", "hits": hits}
        yield {"type": "answer", "answer": _answer(llm, query, hits[:top_k])}
    except AppError as e:
        yield {"type": "error", "code": e.code, "message": e.message}
    yield {"type": "done"}
