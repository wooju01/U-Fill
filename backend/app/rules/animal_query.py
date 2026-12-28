"""동물용 약 문장 검색어('고양이 구내염')를 동물 이름과 찾을 낱말로 나누는 규칙.

동물용 약 자료에는 효능·대상 동물 칸이 없어 제품명·성분에 적힌 글자로만 찾는다.
정규식은 PostgreSQL(~*)에서도 그대로 쓰므로 두 쪽에서 같이 되는 문법만 쓴다.
"""

import re
from dataclasses import dataclass, field

from app.rules.animal_classes import class_ingredients


def _alone(word: str) -> str:
    """한 글자 동물 이름은 앞뒤에 다른 한글이 없을 때만 ('소' ↔ '효소', '개' ↔ '개선')."""
    return f"(?<![가-힣]){word}(?=용|$|[^가-힣])"


def _english(words: str) -> str:
    return f"(?<![a-z])(?:{words})(?![a-z])"


# 동물 → 제품명·성분에서 그 동물을 가리키는 표현
SPECIES: dict[str, str] = {
    "고양이": "고양이|캣(?!슬)|" + _english("cats?|feline|kittens?"),  # '뉴캣슬'(닭 병)은 고양이가 아니다
    "개": "강아지|애견|반려견|케나인|" + _alone("개") + "|" + _english("dogs?|canine|pupp(?:y|ies)"),
    "돼지": "돼지|양돈|자돈|모돈|" + _english("pigs?|swine|porcine"),
    "닭": "닭|양계|육계|산란계|뉴캣슬|" + _english("chickens?|poultry"),
    "소": "송아지|젖소|한우|" + _alone("소") + "|" + _english("cattle|bovine|cows?|calf"),
    "말": "망아지|" + _alone("말") + "|" + _english("horses?|equine"),
    "토끼": "토끼|" + _english("rabbits?"),
    "오리": _alone("오리") + "|" + _english("ducks?"),
    "물고기": "물고기|어류|넙치|광어|" + _english("fish"),
}

# 사용자가 붙여 쓰는 다른 이름
_ALIASES = {"냥이": "고양이", "야옹이": "고양이", "멍멍이": "개", "댕댕이": "개"}
# 약을 가리지 못하는 말
_FILLER = re.compile(
    r"(?:동물|동물용|반려동물|약|약품|의약품|제품|치료|치료제|치료약|먹는|먹이는|바르는|쓰는|좋은|추천|추천해줘|알려줘|찾아줘"
    r"|있는|있을|걸렸을|걸린|때|뭐|뭐야|무슨|어떤|있어|있나요)[?!.]*"
)
_PARTICLE = re.compile(r"(?<=[가-힣]{2})(?:에게|이|가|을|를|은|는|에|의|용|약)$")


@dataclass(frozen=True)
class AnimalQuery:
    species: str | None  # 검색어가 말한 동물의 정규식
    words: list[str]  # 제품명·성분에 모두 적혀 있어야 하는 낱말의 정규식
    classes: list[str] = field(default_factory=list)  # 약 종류('항생제')의 성분 정규식 (성분 칸에만 견준다)


def _species_of(token: str) -> str | None:
    for form in (token, _PARTICLE.sub("", token)):
        name = _ALIASES.get(form, form)
        for species, pattern in SPECIES.items():
            if name == species or re.fullmatch(pattern, name, re.IGNORECASE):
                return species
    return None


def parse_animal_query(query: str) -> AnimalQuery:
    """'고양이 구내염 약' → 동물 고양이, 낱말 ['구내염']."""
    named: list[str] = []
    words: list[str] = []
    classes: list[str] = []
    for token in re.split(r"[\s,]+", query.strip()):
        species = _species_of(token)
        if species:
            named.append(species)
        elif ingredients := class_ingredients(token):
            classes.append(ingredients)
        elif token and not _FILLER.fullmatch(token):
            # 조사일 수 있는 끝 글자는 뗀 것으로 찾는다 ('구내염이' → '구내염')
            words.append(re.escape(_PARTICLE.sub("", token)))
    return AnimalQuery("|".join(SPECIES[s] for s in dict.fromkeys(named)) or None, words, classes)
