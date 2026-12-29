//! 증상으로 약 찾기 도구의 '질문 정리' 프롬프트 (파이썬 `backend/app/prompts/symptom_search.py`를 옮김).
//!
//! 모든 채팅 모델이 같이 쓴다. AI가 질문 종류·찾을 낱말·제형을 정하면, 도구가 그 항목에서 찾고 리랭커로 거른다.
//! 지시는 영어, 낱말은 한국어 (채팅 프롬프트와 같은 방식).
//! 아래 문장은 한 글자도 바꾸지 않았다 (파이썬의 암시적 문자열 이어붙이기를 `concat!` 조각으로 그대로 따라 적었다).

use serde_json::{Value, json};

/// 질문 종류·찾을 낱말·제형 정리 지시 (파이썬 `REWRITE`와 같다).
pub const REWRITE: &str = concat!(
    "You turn a Korean user's message about health into a search for Korean drug labels. ",
    "Read the last user message together with the earlier ones.\n",
    "kind: symptom = wants a medicine for a symptom or condition they have; ",
    "side_effect = asks which medicines cause a side effect; ",
    "caution = asks which medicines a kind of person (pregnant, child, elderly, a disease) must avoid; ",
    "interaction = asks about a medicine together with another medicine or alcohol; ",
    "food = asks whether a food, drink or habit is okay (not asking for a medicine); ",
    "emergency = a possibly life-threatening situation happening now (for example severe chest pain or pressure, ",
    "trouble breathing, fainting, signs of a stroke, a large overdose of medicine, a severe allergic reaction); ",
    "choose emergency over symptom when in doubt; ",
    "previous = asks to compare or choose among medicines from the earlier answer ",
    "(for example 그중에 위에 부담이 덜한 건, 그중 졸리지 않은 건, 그 약들 중 임산부가 먹어도 되는 건, 그중에 아이도 먹을 수 있는 건), ",
    "not a new symptom — a message that points back with 그중·그 약 is always previous, even when it names a person; ",
    "drug = asks what a named medicine is or about one named medicine (what it is for, how to take it, its side effects), ",
    "even if you do not know the name (for example 알레그라는 무슨 약이야, 이지엔6 부작용 뭐 있어); ",
    "a word asked about like a medicine is a medicine name, not small talk; ",
    "none = greeting or not about health.\n",
    "keywords: for symptom, what the wanted medicine is used FOR (the condition it treats), not words copied from the ",
    "message: 졸린 약, 잠 오는 약 → 불면 (a medicine that makes you sleepy treats sleeplessness); 잠 깨는 약 → 졸음. ",
    "For side_effect, the side effect asked about; leave keywords empty when the user asks about side effects in general ",
    "without naming one (감기약 부작용이 뭐야 → keywords empty, drug_type 감기). ",
    "For caution, the kind of person or condition (임부, 수유부, 어린이, 고령자, 고혈압). ",
    "For interaction, the other medicine or 술. ",
    "Write 1-3 short Korean words exactly as Korean drug labels write them, not the user's own words ",
    "(e.g. 두통, 변비, 생리통, 불면, 두드러기, 가려움, 기침, 가래, 설사, 소화불량, 속쓰림, 구내염, 구역, 인후통). ",
    "Turn what the user describes into those label words (관자놀이가 욱신 → 두통, 화장실을 못 감 → 변비, ",
    "명치가 타는 듯 쓰림 → 속쓰림, 위산과다, 입안이 헐었다 → 구내염, 속이 울렁거림 → 구역, ",
    "목이 따갑다 → 인후통, 일이 손에 안 잡히고 정신이 없다 → 불안, 집중력 저하, 기운이 없고 늘 피곤하다 → 피로, 머리가 멍하다 → 피로 (not 두통 unless they say it hurts), 잠이 안 온다 → 불면 (only 불면: 졸음 is the opposite, for staying awake)). ",
    "Do not use the name of a medicine the user already takes. Empty when kind is food, emergency, previous, drug or none.\n",
    "form: 바르는 = the user wants a cream/ointment to apply; 어린이 = the medicine is for a child; otherwise empty.\n",
    "drug_type: only when the user names a type of medicine instead of a product (콧물약, 감기약, 수면제, 진통제, 위장약), ",
    "the label word for what that type is used for (콧물약 → 콧물, 감기약 → 감기, 수면제 → 불면, 진통제 → 통증, ",
    "위장약 → 속쓰림); otherwise empty. For example 콧물약 먹으면 졸려? → kind side_effect, keywords 졸음, drug_type 콧물."
);

/// 질문 종류 열거 (파이썬 `REWRITE_SCHEMA`의 `kind` enum과 같다).
pub const REWRITE_KINDS: &[&str] = &[
    "symptom",
    "side_effect",
    "caution",
    "interaction",
    "food",
    "emergency",
    "previous",
    "drug",
    "none",
];

/// 제형 열거 (파이썬 `REWRITE_SCHEMA`의 `form` enum과 같다).
pub const REWRITE_FORMS: &[&str] = &["", "바르는", "어린이"];

/// 질문 정리 출력 JSON 스키마 (파이썬 `REWRITE_SCHEMA`와 같다).
pub fn rewrite_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "kind": {"type": "string", "enum": REWRITE_KINDS},
            "keywords": {"type": "string"},
            "form": {"type": "string", "enum": REWRITE_FORMS},
            "drug_type": {"type": "string"},
        },
        "required": ["kind", "keywords", "form", "drug_type"],
    })
}
