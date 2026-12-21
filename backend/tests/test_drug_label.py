"""식약처 약 설명서 조회 (의약품 제품 허가정보 → DUR → e약은요) 테스트. 실제 API를 부르지 않는다."""

import httpx

from app.providers.drug_label.base import DrugLabel, LabelSection
from app.providers.drug_label.mfds import MfdsDrugLabel, clean_text, parse_e_drug, parse_permit
from app.services.chat_tools import _label_result, shorten

E_URL = "https://apis.example/e-drug"
P_URL = "https://apis.example/permit"

E_DRUG = {
    "body": {
        "totalCount": 2,
        "items": [
            {"itemName": "어린이해열시럽", "entpName": "가제약", "itemSeq": "1", "efcyQesitm": "<p>해열</p>", "seQesitm": ""},
            {
                "itemName": "해열정",
                "entpName": "나제약",
                "itemSeq": "2",
                "efcyQesitm": "<p>이 약은 해열에 사용합니다.</p>",
                "seQesitm": "<p>발진이 나타나는 경우 복용을 즉각 중지합니다.</p>",
                "atpnQesitm": "매일 세 잔 이상 술을 마시는 사람은 의사와 상의합니다.",
            },
        ],
    }
}

NB_DOC = (
    '<DOC title="사용상의 주의사항" type="NB"><SECTION title="">'
    '<ARTICLE title="1. 경고"><PARAGRAPH><![CDATA[출혈 위험이 있다.]]></PARAGRAPH></ARTICLE>'
    '<ARTICLE title="4. 이상반응"><PARAGRAPH><![CDATA[출혈, 피부 괴사가 보고되었다.]]></PARAGRAPH></ARTICLE>'
    '<ARTICLE title="5. 상호작용"><PARAGRAPH><![CDATA[아스피린과 병용 시 주의.]]></PARAGRAPH></ARTICLE>'
    "</SECTION></DOC>"
)
PERMIT = {
    "body": {
        "items": [
            {
                "ITEM_NAME": "와파린정",
                "ENTP_NAME": "다제약",
                "ITEM_SEQ": "3",
                "EE_DOC_DATA": '<DOC title="효능효과"><SECTION><ARTICLE title="혈전 예방"></ARTICLE></SECTION></DOC>',
                "NB_DOC_DATA": NB_DOC,
            }
        ]
    }
}
NOT_REGISTERED = {"OpenAPI_ServiceResponse": {"cmmMsgHeader": {"errMsg": "SERVICE_KEY_IS_NOT_REGISTERED_ERROR"}}}


def _provider(handler, key="k"):
    return MfdsDrugLabel(E_URL, P_URL, key, 1, transport=httpx.MockTransport(handler))


def test_clean_text_strips_tags_and_cdata():
    assert clean_text("<p>a &amp; <b>b</b></p>") == "a &\nb"
    assert clean_text("<![CDATA[x < y]]>") == "x < y"


def test_parse_e_drug_maps_fields_to_sections():
    labels = parse_e_drug(E_DRUG)
    drug = labels[1]
    assert drug.source == "식약처 e약은요" and drug.url.endswith("itemSeq=2")
    assert drug.section("부작용").startswith("발진") and "술" in drug.section("주의사항")


def test_parse_permit_splits_precautions_by_article():
    drug = parse_permit(PERMIT)[0]
    assert drug.section("부작용") == "4. 이상반응 출혈, 피부 괴사가 보고되었다."
    assert "아스피린" in drug.section("상호작용") and "경고" in drug.section("주의사항")
    assert "혈전 예방" in drug.section("효능")


EMPTY = {"body": {"totalCount": 0, "items": []}}


class _Dur:
    def __init__(self, calls, found=(), error=None):
        self.calls, self.found, self.error = calls, found, error

    def search_by_name(self, name, limit):
        self.calls.append("dur")
        if self.error:
            raise self.error
        return [d for d in self.found if name in d.product_name]


def _ordered(permit, e_drug=EMPTY, dur=(), dur_error=None):
    """(provider, 부른 순서). permit·e_drug가 예외면 시간 초과처럼 던진다."""
    calls = []

    def handler(request):
        is_permit = request.url.path == "/permit"
        calls.append("permit" if is_permit else "e_drug")
        data = permit if is_permit else e_drug
        if data is TimeoutError:
            raise httpx.ReadTimeout("느림", request=request)
        return httpx.Response(200, json=data)

    return MfdsDrugLabel(
        E_URL, P_URL, "k", 1, transport=httpx.MockTransport(handler), dur=_Dur(calls, dur, dur_error)), calls


def _dur_drug(name):
    from app.providers.public_data.dur import build_drug

    return build_drug({"ITEM_SEQ": "9", "ITEM_NAME": name, "ENTP_NAME": "라제약", "CLASS_NO": "[114]해열진통소염제",
                       "ETC_OTC_CODE": "전문의약품"}, ["[임부금기] 가나 성분."])


def test_lookup_asks_permit_first_and_stops():
    # 허가정보에 있으면 e약은요에 있어도 부르지 않는다 (사용자 결정)
    provider, calls = _ordered(PERMIT, E_DRUG)
    assert provider.lookup("와파린 부작용 있어?")[0].source == "식약처 의약품 제품 허가정보"
    assert calls == ["permit"]


def test_lookup_goes_to_dur_then_e_drug():
    provider, calls = _ordered(EMPTY, E_DRUG, dur=[_dur_drug("해열정")])
    label = provider.lookup("해열정 주의사항")[0]
    assert (label.source, label.prescription, calls) == ("식약처 DUR", True, ["permit", "dur"])
    assert "임부금기" in label.section("주의사항") and label.url.endswith("itemSeq=9")

    provider, calls = _ordered(EMPTY, E_DRUG)
    labels = provider.lookup("해열정 부작용 알려줘")
    assert (labels[0].product_name, labels[0].source) == ("해열정", "식약처 e약은요")
    assert calls == ["permit", "dur", "e_drug"]


def test_lookup_skips_unregistered_permit_key():
    # 허가정보 활용신청이 아직 반영되지 않으면(403) 빈 결과 — 백과사전으로 넘어간다
    def handler(request):
        if request.url.path == "/e-drug":
            return httpx.Response(200, json={"body": {"items": []}})
        return httpx.Response(403, json=NOT_REGISTERED)

    assert _provider(handler).lookup("와파린 부작용") == []


def test_lookup_without_key_skips_request():
    def handler(request):
        raise AssertionError("키가 없으면 요청하지 않는다")

    assert _provider(handler, key="").lookup("타이레놀") == []


def test_label_result_shows_asked_sections_only():
    label = DrugLabel("해열정", "나제약", "식약처 e약은요", "https://x", [LabelSection("효능", "해열"), LabelSection("부작용", "발진")])
    result = _label_result([label], "해열정 부작용 알려줘")
    assert "- 부작용: 발진" in result.observation and "효능" not in result.observation
    assert [s.section_type for s in result.label_sources] == ["부작용"]

    missing = _label_result([label], "해열정 보관 어떻게 해?")
    assert "보관법 항목이 없습니다" in missing.observation and missing.label_sources == []


def test_shorten_cuts_at_sentence_end():
    text = "가나다라마바사입니다. " * 100
    short = shorten(text, 100)
    assert short.endswith("입니다. …(이하 생략)") and len(short) < 120


def test_lookup_goes_on_when_a_step_fails():
    # 허가정보·DUR이 실패해도 다음으로 간다. 끝까지 못 찾으면 '확인하지 못함'
    from app.core.exceptions import AppError

    error = AppError("PUBLIC_API_ERROR", "DUR API 호출 실패", 502)
    provider, calls = _ordered(TimeoutError, E_DRUG, dur_error=error)
    assert provider.lookup("해열정")[0].source == "식약처 e약은요"
    assert calls == ["permit", "dur", "e_drug"]  # 남은 시간이 모자라면(타임아웃 1초) 다시 부르지 않는다
    found = _ordered(TimeoutError)[0].lookup("해열정")
    assert found == [] and found.failed
    assert not _ordered(EMPTY)[0].lookup("해열정").failed


def test_label_tool_picks_sections_from_last_question_only():
    from types import SimpleNamespace

    from app.services.chat_tools import lookup_drug_label

    label = DrugLabel(
        "프라네어캡슐", "나제약", "식약처 의약품 제품 허가정보", "https://x",
        [LabelSection("효능", "천식"), LabelSection("부작용", "쇼크"), LabelSection("주의사항", "유당")],
    )
    ctx = SimpleNamespace(
        label=SimpleNamespace(lookup=lambda q, need=(): [label]),
        search_text="프라네어캡슐",
        # 최근 질문을 합친 것 — 앞 질문의 '뭐야'가 섞여 있다
        asked="탁센 뭐야? 요약해서 알려줘 프라네어캡슐은?",
        last_question="프라네어캡슐은?",
        found_labels=[],
    )
    result = lookup_drug_label(ctx)
    # 마지막 질문에 항목 낱말이 없으니 기본(효능·부작용·주의사항)을 넘긴다
    assert [s.section_type for s in result.label_sources] == ["효능", "부작용", "주의사항"]


def test_parse_permit_reads_prescription_flag():
    from app.providers.drug_label.mfds import parse_permit

    doc = "<DOC><SECTION><ARTICLE title='1. 이상반응'><PARAGRAPH>출혈</PARAGRAPH></ARTICLE></SECTION></DOC>"
    data = {"body": {"items": [
        {"ITEM_NAME": "와파린정", "ENTP_NAME": "가", "ITEM_SEQ": "1", "ETC_OTC_CODE": "전문의약품", "NB_DOC_DATA": doc},
        {"ITEM_NAME": "해열정", "ENTP_NAME": "나", "ITEM_SEQ": "2", "ETC_OTC_CODE": "일반의약품", "NB_DOC_DATA": doc},
    ]}}
    labels = parse_permit(data)
    assert [(lb.product_name, lb.prescription) for lb in labels] == [("와파린정", True), ("해열정", False)]


def test_label_result_overview_shows_default_sections_shorter():
    # 약 이름만 물으면 효능·사용법·부작용·주의사항·상호작용을 넘기고, 항목마다 정해 둔 길이로 자른다
    long_text = "이 약은 주의가 필요하다. " * 60
    label = DrugLabel(
        "해열정",
        "나제약",
        "식약처 의약품 제품 허가정보",
        "https://x",
        [LabelSection(t, long_text) for t in ("효능", "부작용", "주의사항", "상호작용")],
    )
    result = _label_result([label], "해열정")
    assert [s.section_type for s in result.label_sources] == ["효능", "부작용", "주의사항", "상호작용"]
    assert "사용법 항목이 없습니다" in result.observation
    lines = {line.split(":", 1)[0]: line for line in result.observation.splitlines() if line.startswith("- ")}
    # 상호작용은 뒤쪽 괄호의 약 이름이 잘리지 않게 400자까지 (_OVERVIEW_LIMITS)
    assert len(lines["- 효능"]) < 230 and len(lines["- 상호작용"]) < 430
    asked = _label_result([label], "해열정 부작용 알려줘")
    assert len(asked.observation) > 500


def test_compact_items_keeps_every_numbered_item():
    from app.services.chat_tools import compact_items

    text = (
        "3. 이상반응 1) 쇼크 : 쇼크 또는 아나필락시스모양 증상(빈도불명)이 나타날 수 있으므로 주의깊게 관찰한다. 혈압저하, 의식장애가 나타나면 투여를 중지한다.\n"
        "4) 호흡기계 : 발열, 기침, 호흡곤란, 흉부 X선 비정상, 호산구증가 등을 수반한 간질성 폐렴과 호산구성 폐렴(0.02%)이 나타날 수 있다.\n"
        "8) 소화기계 : 때때로 구역, 복통, 설사가 나타날 수 있다.\n"
        "2) 이 약은 유당을 함유하므로 갈락토오스 불내성(galactose intolerance) 환자에게는 투여하지 않는다."
    )
    out = compact_items(text, per_item=80).splitlines()
    # 항목마다 한 줄, 뒤쪽 항목(흔한 부작용)까지 남는다
    assert out[0] == "3. 이상반응"
    assert out[3] == "8) 소화기계 : 때때로 구역, 복통, 설사가 나타날 수 있다."
    # 길면 쉼표·마침표에서 끊고, 괄호 안 숫자가 잘려 남지 않게 한다
    assert out[1].endswith(" …") and len(out[1]) <= 82
    assert "(0" not in out[2]
    # 괄호 속 영어는 뺀다
    assert "galactose" not in out[4]


def test_compact_items_keeps_unnumbered_label_whole():
    """e약은요 주의사항처럼 번호 없이 줄바꿈으로만 나뉜 글은 줄이지 않는다 (뒤쪽 '임부'·'12세 미만'이 빠지지 않게)."""
    from app.services.chat_tools import compact_items
    from app.services.chat_tools.labels import _OVERVIEW_LIMITS, shorten

    text = (
        "매일 세 잔 이상 정기적 음주자가 이 약 또는 다른 해열진통제를 복용할 때는 의사 또는 약사와 상의하십시오. 간손상을 일으킬 수 있습니다.\n"
        "이 약에 과민증, 소화성궤양, 심한 혈액 이상, 간장애 환자, 12세 미만의 소아는 이 약을 복용하지 마십시오.\n"
        "이 약을 복용하기 전에 과민증 경험자, 간장애, 출혈경향, 기관지천식 환자, 고령자(노인), 임부 또는 수유부는 의사 또는 약사와 상의하십시오.\n"
        "복용 중에 음주하지 마십시오."
    )
    assert compact_items(text) == text
    out = shorten(compact_items(text), _OVERVIEW_LIMITS["주의사항"])
    assert "임부 또는 수유부" in out and "12세 미만" in out and "복용 중에 음주하지 마십시오." in out


def test_name_candidates_adds_name_without_strength():
    # 실측: '타이레놀정500밀리그램'은 식약처 제품명이 '…밀리그람'이라 0건
    from app.providers.drug_label.mfds import name_candidates

    assert name_candidates("타이레놀정500밀리그램") == ["타이레놀정500밀리그램", "타이레놀정"]
    assert name_candidates("프라네어캡슐 부작용") == ["프라네어캡슐"]


def test_rank_drops_short_word_in_middle_of_name():
    # 실측: '머리가 어지러워'의 '머리'로 찾아 둥근머리버물리겔(벌레 물린 데 바르는 약)을 근거로 씀
    from app.providers.drug_label.base import DrugLabel
    from app.providers.drug_label.mfds import rank

    labels = [DrugLabel("둥근머리겔 (예시)", "", "", ""), DrugLabel("머리정 (예시)", "", "", "")]
    assert [lb.product_name for lb in rank(labels, "머리")] == ["머리정 (예시)"]
    # 3글자 이상은 이름 중간에 있어도 쓴다 ('타이레놀' → 어린이타이레놀)
    labels = [DrugLabel("어린이타이레놀 (예시)", "", "", ""), DrugLabel("타이레놀정 (예시)", "", "", "")]
    assert [lb.product_name for lb in rank(labels, "타이레놀")] == ["타이레놀정 (예시)", "어린이타이레놀 (예시)"]


def test_permit_doc_of_otc_drug_has_side_effects_and_interactions():
    # 일반의약품은 '이상반응'·'상호작용' 조가 없다 (실측: 타이레놀정500밀리그람)
    from app.providers.drug_label.mfds import parse_permit_doc

    doc = "<DOC>" + "".join(f'<ARTICLE title="{t}"><PARAGRAPH><![CDATA[{b}]]></PARAGRAPH></ARTICLE>' for t, b in (
        ("2. 다음과 같은 사람은 이 약을 복용하지 말 것", "1) 과민증 환자&#10;"),
        ("3. 다음과 같은 사람은 이 약을 복용하기 전에 의사, 약사와 상의할 것", "11) 다음의 약물을 복용하는 환자 : 와파린"),
        ("4. 다음과 같은 경우 이 약의 복용을 즉각 중지하고 의사, 약사와 상의할 것", "발진, 구역"),
        ("5. 기타 주의할 사항", "(6) 다른 소염진통제와 함께 복용하는 것은 피한다."),
        ("6. 저장상의 주의사항", "실온 보관"),
    )) + "</DOC>"
    sections = parse_permit_doc(doc, "주의사항")
    by = {s.section_type: s.body for s in sections}
    assert "발진" in by["부작용"] and "실온" in by["보관법"]
    assert by["상호작용"].splitlines() == [
        "다음과 같은 사람은 이 약을 복용하기 전에 의사, 약사와 상의할 것: 11) 다음의 약물을 복용하는 환자 : 와파린",
        "(6) 다른 소염진통제와 함께 복용하는 것은 피한다.",
    ]
    # '상호작용' 조가 있으면 모으지 않는다
    assert [s.section_type for s in parse_permit_doc(NB_DOC, "주의사항")] == ["주의사항", "부작용", "상호작용"]


def test_rank_puts_active_drug_first_when_name_does_not_start_with_word():
    from app.providers.drug_label.mfds import rank

    labels = [DrugLabel("가나와파린정", "", "", "", cancelled="취하"), DrugLabel("쿠파린정(와파린나트륨)", "", "", "")]
    assert rank(labels, "와파린")[0].product_name.startswith("쿠파린정")


def test_lookup_goes_on_when_asked_section_is_missing():
    # 실측: '지르텍 부작용'에 DUR(부작용 칸 없음)에서 멈춰 '부작용은 찾은 자료에 없어요'로 끝남
    provider, calls = _ordered(TimeoutError, E_DRUG, dur=[_dur_drug("해열정")])
    label = provider.lookup("해열정", need=["부작용"])[0]
    assert (label.source, calls) == ("식약처 e약은요", ["permit", "dur", "e_drug"])
    assert label.section("부작용") and label.prescription  # DUR에서 안 전문의약품 표시는 이어받는다

    # 다음 자료에 다른 약뿐이거나 거기에도 없으면 앞에서 찾은 자료를 쓴다
    provider, _ = _ordered(EMPTY, E_DRUG, dur=[_dur_drug("해열정에스")])
    assert provider.lookup("해열정", need=["부작용"])[0].product_name == "해열정에스"
    assert _ordered(EMPTY, EMPTY, dur=[_dur_drug("해열정")])[0].lookup("해열정", need=["부작용"])[0].source == "식약처 DUR"

    # 앞 자료에 다 있으면 거기서 멈춘다
    provider, calls = _ordered(PERMIT, E_DRUG)
    assert provider.lookup("와파린", need=["부작용"]) and calls == ["permit"]


def test_lookup_retries_permit_once_on_timeout():
    # 허가정보가 시간 초과면 남은 시간 안에서 한 번만 다시 부른다 (2026-12-17 사용자 결정)
    calls = []

    def handler(request):
        calls.append(request.url.path)
        if request.url.path == "/permit" and calls.count("/permit") == 1:
            raise httpx.ReadTimeout("느림", request=request)
        return httpx.Response(200, json=PERMIT if request.url.path == "/permit" else EMPTY)

    provider = MfdsDrugLabel(E_URL, P_URL, "k", 20, transport=httpx.MockTransport(handler))
    assert provider.lookup("와파린 부작용 있어?")[0].source == "식약처 의약품 제품 허가정보"
    assert calls == ["/permit", "/permit"]

    # 두 번째도 실패하면 더 부르지 않고 다음 단계로
    calls.clear()

    def always_slow(request):
        calls.append(request.url.path)
        if request.url.path == "/permit":
            raise httpx.ReadTimeout("느림", request=request)
        return httpx.Response(200, json=EMPTY)

    provider = MfdsDrugLabel(E_URL, P_URL, "k", 20, transport=httpx.MockTransport(always_slow))
    assert provider.lookup("와파린").failed
    assert calls == ["/permit", "/permit", "/e-drug"]
