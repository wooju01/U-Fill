"""채팅 질문이 약국·병원 '찾기'인지 가려낸다 ('내 주변 약국 알려줘', '강남역 근처 병원 어디 있어?').

AI를 부르지 않고 지도로 바로 답하는 질문이라 좁게 잡는다: 아는 말을 하나씩 지우고 모르는 말이 남으면 None을 돌려줘
지금처럼 AI가 답하게 한다 ('근처 약국에서 타이레놀 살 수 있어?', '언제 병원 갔는지 알려줘', '병원에 가야 해?').
"""

import re
from dataclasses import dataclass

from app.rules.symptoms import SYMPTOMS


@dataclass(frozen=True)
class PlaceRequest:
    kinds: tuple[str, ...]  # "pharmacy"·"hospital"
    place: str  # 찾을 장소 이름, 비면 내 위치
    symptom: bool = False  # 아프다는 말이 함께 있음 (급하면 119 안내를 붙인다)
    department: bool = False  # 진료과목을 말함 (지도는 진료과목으로 고르지 못한다)


# 자료에 없거나 지도로 답하면 안 되는 것
_OTHER_PLACE = re.compile(r"동물|응급실|보건소|수의")
_DEPARTMENT = (
    r"소아청소년과|소아과|산부인과|이비인후과|정형외과|신경외과|성형외과|피부과|비뇨의학과|비뇨기과"
    r"|정신건강의학과|정신과|가정의학과|신경과|내과|외과|안과|치과|한의원"
)
_PARTICLE = r"(?:들)?(?:이랑|하고|이나|이|가|을|를|은|는|도|과|와|랑|의)?(?![가-힣])"
_PHARMACY = re.compile(r"약국" + _PARTICLE)
_HOSPITAL = re.compile(rf"(?:{_DEPARTMENT}|병원|의원)" + _PARTICLE)

_NEAR_WORD = r"(?:근처|주변|주위|인근|부근|가까이|근방)"
_NEAR = re.compile(rf"\s*(?:에서\s*)?(?:가까운|{_NEAR_WORD}(?:에서|에는|에|의|인데|으로|로|쪽)?(?![가-힣]))(?:\s*(?:에\s*)?있는)?|에\s*있는(?![가-힣])")
# 내 위치를 가리키는 말
_ME = re.compile(
    rf"(?<![가-힣])(?:(?:내|제|나의|나|우리|저희)\s*(?:집|동네|위치|근처|주변|주위)|(?:지금|현재)\s*위치|(?:이|요)\s*(?:근처|주변|근방|동네)|여기)"
    rf"\s*(?:에서|서|에|의)?\s*(?:{_NEAR_WORD})?(?:에서|에는|에|의)?(?![가-힣])"
)
# 이름 붙은 병원 둘레 ('서울대병원 근처 약국')
_LANDMARK = re.compile(rf"([가-힣A-Za-z0-9]+(?:병원|의원))\s*(?:{_NEAR_WORD}(?:에|의)?|앞|옆)(?:\s*(?:에\s*)?있는)?\s+(?=\S)")
# 종류 낱말에 붙여 쓴 말 ('병원알려줘', '약국이랑병원', '약국좀 찾아줘') — 띄어 쓴 것과 똑같이 읽는다
_KIND_WORD = rf"(?:{_DEPARTMENT}|약국|병원|의원)"
_GLUED_ASK = re.compile(rf"({_KIND_WORD}(?:들)?(?:이랑|하고|이나|이|을|은|도)?)(?=좀|알려|보여|찾아|추천|어디|있어|있나|있니|있을까|위치|지도)")
_GLUED_KINDS = re.compile(rf"({_KIND_WORD}(?:이랑|하고|이나|과|와|랑))(?={_KIND_WORD})")
_GLUED_PLEASE = re.compile(r"(?<![가-힣])좀(?=알려|보여|찾아|추천)")
# 문을 열었는지 묻는 말
_OPEN = re.compile(r"(?:문\s*)?(?:을\s*)?(?<![가-힣])(?:연|여는|열린|열었\S{0,2}|열려\S{0,3}|영업\s*(?:중인|중|하는)|진료\s*(?:중인|중|하는)|하는|심야|야간|24시간?)(?![가-힣])|문\s*(?:연|여는)")
_WHERE = re.compile(r"(?<![가-힣])어디\s*(?:에\s*)?(?:있\S{0,3}|야|예요|에요|인지|인가요|지)?(?![가-힣])|찾아\S{0,4}|찾고|찾을래\S?|지도\S{0,2}|(?<![가-힣])위치(?:가|를|는|좀)?(?![가-힣])")
# 뜻이 없어 지워도 되는 말
_FILLER = re.compile(
    r"좀|혹시|그럼|그러면|근데|지금|현재|오늘|이번|주말|주말에|일요일|일요일에|토요일|토요일에|공휴일|공휴일에|밤에|새벽에|저녁에|늦게까지"
    r"|제일|가장|있는|있어|있어요|있나|있나요|있을까|있을까요|있니|있는지|알려|알려줘|알려줘요|알려주세요|알려줄래|보여|보여줘|보여줘요|보여주세요|보여줄래|줘|주세요|줄래|주라"
    r"|추천|추천해|추천해줘|추천해주세요|해줘|해주세요|싶어|싶어요|싶은데|전화번호|수|그러는데|그런데|목록|리스트|몇|곳|군데|및|또는|다|다시|바로|빨리|쪽"
)
# 병원에 가려는 까닭 ('병원에 가야 하는데 …') — '가야 해?'처럼 갈지 묻는 말은 넣지 않는다
_GOING = re.compile(r"(?<=\s)에?\s*(?:가야\s*(?:하는데|되는데|할\s*것\s*같은데)|가고\s*싶은데|가려고\s*(?:하는데|해))(?![가-힣])")
_KIND_GOING = re.compile(r"((?:약국|병원))에\s+(?=가야\s*(?:하|되|할)|가고\s*싶은데|가려고)")
# 아프다는 말 (증상 사전 + 몸 부위·감기)
# 감기처럼 뒤에 '걸렸는데'가 붙는 말을 증상 사전보다 먼저 봐야 뒷말까지 지워진다
_SICK = re.compile(
    r"(?<![가-힣])(?:아이|아기|애|딸|아들|엄마|아빠|어머니|아버지|남편|아내|할머니|할아버지)(?:가|이)(?![가-힣])"
    r"|(?<![가-힣])(?:감기|몸살|독감|열이|열나)\S*(?:\s*(?:걸렸|걸려|나서|나는데|때문에)\S*)?"
    r"|(?:[가-힣]{1,4}\s*)?(?<![가-힣])(?:너무\s*|좀\s*|많이\s*)?(?:아프|아파|아픈|아플|다쳤|다쳐|다친)\S*|"
    + "|".join(f"(?:{p.pattern})" + r"\S*" for p, _ in SYMPTOMS)
)

_REGION = r"(?:서울|부산|대구|인천|광주|대전|울산|세종|제주|경기|강원|충북|충남|전북|전남|경북|경남|수원|성남|용인|고양|창원|천안|청주|전주|포항|강남|홍대|신촌|잠실|판교|분당|일산|동탄|해운대|여의도)(?:특별시|광역시|특별자치시|특별자치도|도|시)?"
# 가까이라는 말이 없어도 장소로 보는 낱말
_AREA = re.compile(rf"{_REGION}|[가-힣]{{1,8}}\d*(?:역|동|구|시|군|읍)")
_NOT_AREA = re.compile(r"(?:운|행|활|감|자|충|변|노)동|(?:도|친|입|출)구|즉시|임시|몇시|통역|면역|지역|구역|무역")
# 장소 이름일 수 없는 말 (가리키는 말·흔한 낱말·이어지는 말끝)
_NOT_PLACE = re.compile(
    r"그|저|거기|저기|그곳|회사|학교|직장|집|숙소|호텔|역|친구\S*|엄마\S*|부모님\S*|어느|어떤|무슨|언제|왜|어제|그제|지난\S*|최근\S*|아까|약|처방\S*|봉투|\S*정보"
    r"|\S+(?:는데|인데|려고|니까|말고|에서|해서|아서|어서|으면|하면|에게|한테|습니다|어요|아요)"
)
_AREA_PARTICLE = re.compile(r"(?<=[가-힣0-9])(?:에서|에는|에|쪽에|쪽|의)$")
_MAX_PLACE = 40


def _place_name(text: str, near: bool) -> str | None:
    """남은 말이 장소 이름이면 그 이름, 아니면 None. near: 바로 뒤에 '근처' 같은 말이 있었다."""
    words = [w for w in text.split() if not _FILLER.fullmatch(w)]
    if not words:
        return ""
    words[-1] = _AREA_PARTICLE.sub("", words[-1]) or words[-1]
    if len(words) > 3 or any(_NOT_PLACE.fullmatch(w) for w in words):
        return None

    def area(word: str) -> bool:
        return bool(_AREA.fullmatch(word)) and not _NOT_AREA.fullmatch(word)

    # 앞말은 늘 지역 이름이어야 한다 ('서울 시청'은 되고 '타이레놀 강남역'은 안 됨)
    last = words[-1]
    front = words[:-1]
    # 도로명 주소 ('테헤란로 152')
    address = bool(front) and bool(re.fullmatch(r"\d+(?:-\d+)?", last)) and bool(re.fullmatch(r"[가-힣0-9]+(?:로|길)", front[-1]))
    if not all(area(w) for w in (front[:-1] if address else front)):
        return None
    if not (near or address or area(last)):
        return None
    name = " ".join(words)
    return name if len(name) <= _MAX_PLACE else None


def find_place_request(question: str) -> PlaceRequest | None:
    """약국·병원을 찾아 달라는 질문이면 종류와 장소, 아니면 None."""
    text = " " + re.sub(r"[?!.,~…'\"“”‘’()]+", " ", question).strip() + " "
    if _OTHER_PLACE.search(text):
        return None
    # 붙여 쓴 '강남역근처약국'도 읽게 띄운다
    text = re.sub(rf"({_NEAR_WORD}|가까운)(?=약국|병원|의원|{_DEPARTMENT})", r"\1 ", text)

    text = _GLUED_KINDS.sub(r"\1 ", text)
    text = _GLUED_PLEASE.sub("좀 ", _GLUED_ASK.sub(r"\1 ", text))

    landmark = ""
    # '근처병원 주변'처럼 이름이 아닌 말이 붙은 것은 아래에서 띄어져 걸리지 않는다
    if (m := _LANDMARK.search(text)) and (_PHARMACY.search(text, m.end()) or _HOSPITAL.search(text, m.end())):
        landmark = m.group(1)
        text = text[: m.start()] + " " + text[m.end() :]

    text = _KIND_GOING.sub(r"\1 ", text)
    kinds = tuple(k for k, p in (("pharmacy", _PHARMACY), ("hospital", _HOSPITAL)) if p.search(text))
    if not kinds:
        return None
    department = bool(re.search(_DEPARTMENT, text))
    # 종류 낱말 자리는 표시로 바꿔 앞뒤 말을 가른다
    text = _HOSPITAL.sub(" | ", _PHARMACY.sub(" | ", text))

    text, going = _GOING.subn(" ", text)
    text, sick = _SICK.subn(" ", text)
    text, me = _ME.subn(" ", text)
    text, opened = _OPEN.subn(" ", text)
    text, where = _WHERE.subn(" ", text)

    place = landmark
    near = _NEAR.search(text)
    if near:
        # '근처' 바로 앞 덩어리만 장소로 보고, 나머지에는 지워도 되는 말만 남아야 한다
        before = text[: near.start()].rsplit("|", 1)
        named = _place_name(before[-1], near=True)
        rest = (before[0] if len(before) > 1 else "") + " | " + _NEAR.sub(" ", text[near.end() :])
    else:
        named, rest = "", text
    if named is None:
        return None
    for chunk in rest.split("|"):
        other = _place_name(chunk, near=False)
        if other is None:
            return None
        if other:
            if named:
                return None  # 장소가 둘이면 어느 쪽인지 모른다
            named = other
    if named and (place or me):
        return None
    place = place or named

    # 장소도 '내 주변'도 찾는 말도 없으면('병원', '병원에 가야 하는데') 찾기 질문이 아니다
    asked = re.search(r"알려|보여|추천", text)
    if not (place or near or me or where or opened or asked):
        return None
    return PlaceRequest(kinds=kinds, place=place, symptom=bool(sick), department=department)


_KIND_NAMES = {"pharmacy": "약국", "hospital": "병원"}


def place_reply(req: PlaceRequest) -> str:
    """지도 위에 붙는 정해진 안내 글. 실제 목록·거리는 화면이 불러와 지도로 보여 준다."""
    names = "·".join(_KIND_NAMES[k] for k in req.kinds)
    lines = [f"{req.place or '내 위치'} 주변 {names}을 지도로 보여 드릴게요. 핀을 누르면 운영 시간과 전화번호, 길찾기를 볼 수 있어요."]
    if req.department:
        lines.append("진료과목으로 골라 보여 드리지는 못해요. 병원 핀을 눌러 진료과목을 확인해 주세요.")
    lines.append("운영 시간은 실제와 다를 수 있으니 가기 전에 전화로 확인해 주세요.")
    if req.symptom:
        lines.append("증상이 심하거나 갑자기 나빠지면 기다리지 말고 바로 119에 연락하세요.")
    return "\n\n".join([lines[0], " ".join(lines[1:])])
