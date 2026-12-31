//! 민감정보 동의 기록 저장소. Python `repositories/consents.py`의 Rust 대응이다.
//!
//! `ConsentsRepository`(Protocol 그대로) + `InMemoryConsentsRepository` +
//! `SqlConsentsRepository`, 그리고 동의서 전문용 `ConsentFormsRepository` +
//! `InMemoryConsentFormsRepository` + `SqlConsentFormsRepository`를 둔다.
//! Sql은 async라 트레이트 대신 같은 이름의 고유 메서드를 두며,
//! 못 찾음은 `Ok(None)`, 삭제 건수는 `Ok(개수)`로 돌린다.
//! 오류 변환은 `crate::db::RepoError: From<sqlx::Error>`를 가정한다.
//!
//! // TX: 회원 탈퇴·동의 철회처럼 여러 저장소를 함께 지울 때는
//! // services 단계에서 pool.begin()으로 묶는다.

use chrono::{DateTime, Utc};

use crate::schemas::consents::{ConsentForm, PrivacyConsent};

/// 동의 기록 저장소 인터페이스. Python `ConsentsRepository` 그대로다.
pub trait ConsentsRepository {
    fn get(&self, user_id: &str, consent_key: &str, version: &str) -> Option<PrivacyConsent>;
    fn add(&mut self, consent: PrivacyConsent) -> PrivacyConsent;
    fn delete(&mut self, user_id: &str, consent_key: &str) -> i64;
    fn delete_user(&mut self, user_id: &str) -> i64;
    fn next_id(&self) -> i64;
}

/// mock 저장소. 서버를 재시작하면 초기화된다.
#[derive(Debug, Default)]
pub struct InMemoryConsentsRepository {
    items: Vec<PrivacyConsent>,
}

impl InMemoryConsentsRepository {
    /// 빈 저장소를 만든다.
    pub fn new() -> Self {
        Self { items: Vec::new() }
    }
}

impl ConsentsRepository for InMemoryConsentsRepository {
    fn get(&self, user_id: &str, consent_key: &str, version: &str) -> Option<PrivacyConsent> {
        self.items
            .iter()
            .find(|c| c.user_id == user_id && c.consent_key == consent_key && c.version == version)
            .cloned()
    }

    fn add(&mut self, consent: PrivacyConsent) -> PrivacyConsent {
        self.items.push(consent.clone());
        consent
    }

    fn delete(&mut self, user_id: &str, consent_key: &str) -> i64 {
        let before = self.items.len();
        self.items
            .retain(|c| !(c.user_id == user_id && c.consent_key == consent_key));
        (before - self.items.len()) as i64
    }

    fn delete_user(&mut self, user_id: &str) -> i64 {
        let before = self.items.len();
        self.items.retain(|c| c.user_id != user_id);
        (before - self.items.len()) as i64
    }

    fn next_id(&self) -> i64 {
        self.items.iter().map(|c| c.id).max().unwrap_or(0) + 1
    }
}

/// DB 행 모양 (`privacy_consents` 테이블). user_id는 DB에서 숫자다.
struct PrivacyConsentRow {
    id: i32,
    user_id: i32,
    consent_key: String,
    version: String,
    agreed_at: DateTime<Utc>,
    created_at: DateTime<Utc>,
}

impl PrivacyConsentRow {
    /// 행을 스키마로 바꾼다 (user_id는 숫자를 글자로 바꾼다).
    fn into_schema(self) -> PrivacyConsent {
        PrivacyConsent {
            id: self.id as i64,
            user_id: self.user_id.to_string(),
            consent_key: self.consent_key,
            version: self.version,
            agreed_at: self.agreed_at,
            created_at: self.created_at,
        }
    }
}

/// 글자 user_id를 숫자 id로 바꾼다. 서비스는 항상 숫자 글자를 넘기므로,
/// 잘못된 값은 0으로 바꿔 못 찾음으로 처리한다 (DB `CHECK (user_id > 0)`).
fn parse_user_id(user_id: &str) -> i32 {
    user_id.parse::<i32>().unwrap_or(0)
}

/// `privacy_consents` 테이블 저장소. id는 DB 자동 번호를 쓴다.
pub struct SqlConsentsRepository {
    pool: sqlx::PgPool,
}

impl SqlConsentsRepository {
    /// 연결 풀을 받아 저장소를 만든다.
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }

    /// 한 건을 찾는다. 없으면 `Ok(None)`이다.
    pub async fn get(
        &self,
        user_id: &str,
        consent_key: &str,
        version: &str,
    ) -> Result<Option<PrivacyConsent>, crate::db::RepoError> {
        let uid = parse_user_id(user_id);
        let row = sqlx::query_as!(
            PrivacyConsentRow,
            r#"SELECT id, user_id, consent_key, version, agreed_at, created_at
               FROM privacy_consents
               WHERE user_id = $1 AND consent_key = $2 AND version = $3"#,
            uid,
            consent_key,
            version
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(row.map(PrivacyConsentRow::into_schema))
    }

    /// 한 건을 넣는다. 동의·생성 시각은 지금 시각으로 찍는다.
    pub async fn add(
        &self,
        consent: PrivacyConsent,
    ) -> Result<PrivacyConsent, crate::db::RepoError> {
        let uid = parse_user_id(&consent.user_id);
        let row = sqlx::query_as!(
            PrivacyConsentRow,
            r#"INSERT INTO privacy_consents (user_id, consent_key, version, agreed_at, created_at)
               VALUES ($1, $2, $3, NOW(), NOW())
               RETURNING id, user_id, consent_key, version, agreed_at, created_at"#,
            uid,
            consent.consent_key,
            consent.version
        )
        .fetch_one(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(row.into_schema())
    }

    /// 사용자·키가 같은 기록을 모두 지우고 지운 개수를 돌린다.
    pub async fn delete(
        &self,
        user_id: &str,
        consent_key: &str,
    ) -> Result<i64, crate::db::RepoError> {
        let uid = parse_user_id(user_id);
        let done = sqlx::query!(
            r#"DELETE FROM privacy_consents WHERE user_id = $1 AND consent_key = $2"#,
            uid,
            consent_key
        )
        .execute(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(done.rows_affected() as i64)
    }

    /// 사용자의 기록을 모두 지우고 지운 개수를 돌린다.
    pub async fn delete_user(&self, user_id: &str) -> Result<i64, crate::db::RepoError> {
        let uid = parse_user_id(user_id);
        let done = sqlx::query!(r#"DELETE FROM privacy_consents WHERE user_id = $1"#, uid)
            .execute(&self.pool)
            .await
            .map_err(crate::db::RepoError::from)?;
        Ok(done.rows_affected() as i64)
    }

    /// 자리표시자다. SQL 추가는 DB 자동 번호를 쓰므로 항상 0을 돌린다 (Python과 같다).
    pub async fn next_id(&self) -> Result<i64, crate::db::RepoError> {
        Ok(0)
    }
}

/// 새 DB에 처음 넣는 동의서 전문 (마이그레이션 0015·0016·0021이 같은 행을 넣는다, 가장 새 버전을 쓴다).
/// 실행 중 출처는 항상 DB이며 여기는 메모리 저장소·테스트 부팅용 씨앗이다.
pub fn seed_forms() -> Vec<ConsentForm> {
    vec![
        ConsentForm {
            key: "health_info".to_string(),
            version: "2026-12-14".to_string(),
            title: "민감정보(건강정보) 수집·이용 동의서".to_string(),
            intro: "이 동의는 일회성 승인이 아니라 U-Fill을 사용하는 동안 계속 유효하며, 철회하기 전까지 유지됩니다."
                .to_string(),
            text: r#"U-Fill은 「개인정보 보호법」 제23조에 따라 아래와 같이 민감정보를 수집·이용합니다.

1. 수집·이용 목적
U-Fill을 사용하는 동안 아래 목적으로 건강정보를 계속 수집·이용합니다: 복약 내역 등록·조회(심평원 진료정보 가져오기, 약 봉투 사진), 하루 복용 일정 정리, 병용금기·효능군중복 경고, 복용 요약 제공. 서비스 이용 중 새로 등록·가져오는 기록은 같은 목적을 위해 별도 동의 없이 계속 수집·이용됩니다.

2. 수집 항목
- 심평원 진료정보: 진료일자, 진료기관·진료과, 입원·외래 구분, 주상병코드·주상병명, 내원일수, 진료비(총액·혜택액·본인부담액), 처방·조제 약품명·성분명, 1회 투약량, 1일 투여횟수, 총 투약일수
- 약 봉투 사진: 사진에서 읽은 약 이름, 복용방법(1회 양·하루 횟수·일수·복용 시간), 조제일자

3. 민감정보 고지
위 항목 중 상병·처방·복약 정보는 건강에 관한 정보로서 민감정보에 해당합니다.

4. 보유·이용 기간
위 정보는 U-Fill 서비스 이용이 이어지는 동안 보관됩니다(회원 탈퇴 시 지체 없이 파기). 심평원 파일 원본·비밀번호(생년월일)는 브라우저에서만 처리하고 서버에 저장하지 않습니다. 약 봉투 사진 원본과 사진에서 읽은 글자 전체(환자 이름·병원·약국 정보 포함)는 저장하지 않으며, 서비스 이용에 필요한 복약 정보만 계속 저장·이용합니다.

5. 동의 거부 및 철회
동의를 거부할 수 있으며, 거부 시 진료정보 가져오기와 약 봉투 사진 결과 자동 저장을 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보를 삭제합니다. 동의 내용이 바뀌면 새 버전에 다시 동의해야 합니다.

시행일: 2026년 12월 14일 / U-Fill (수업 프로젝트)"#
                .to_string(),
            caution_key: "동의 거부 및 철회".to_string(),
            caution_text: "언제든 동의를 거부하거나 철회할 수 있습니다. 거부 시 진료정보 가져오기와 약 봉투 사진 결과 자동 저장을 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보를 모두 삭제합니다."
                .to_string(),
        },
        // 2026-12-16: AI 채팅에 올린 사진(보기용으로 줄인 사진)을 대화와 함께 저장 — 2·3·4·5번과 주의 문구가 바뀜
        ConsentForm {
            key: "health_info".to_string(),
            version: "2026-12-16".to_string(),
            title: "민감정보(건강정보) 수집·이용 동의서".to_string(),
            intro: "이 동의는 일회성 승인이 아니라 U-Fill을 사용하는 동안 계속 유효하며, 철회하기 전까지 유지됩니다."
                .to_string(),
            text: r#"U-Fill은 「개인정보 보호법」 제23조에 따라 아래와 같이 민감정보를 수집·이용합니다.

1. 수집·이용 목적
U-Fill을 사용하는 동안 아래 목적으로 건강정보를 계속 수집·이용합니다: 복약 내역 등록·조회(심평원 진료정보 가져오기, 약 봉투 사진), 하루 복용 일정 정리, 병용금기·효능군중복 경고, 복용 요약 제공, AI 채팅에서 어떤 사진으로 질문했는지 다시 보기. 서비스 이용 중 새로 등록·가져오는 기록은 같은 목적을 위해 별도 동의 없이 계속 수집·이용됩니다.

2. 수집 항목
- 심평원 진료정보: 진료일자, 진료기관·진료과, 입원·외래 구분, 주상병코드·주상병명, 내원일수, 진료비(총액·혜택액·본인부담액), 처방·조제 약품명·성분명, 1회 투약량, 1일 투여횟수, 총 투약일수
- 약 봉투 사진: 사진에서 읽은 약 이름, 복용방법(1회 양·하루 횟수·일수·복용 시간), 조제일자
- AI 채팅에 올린 사진: 보기용으로 줄인 사진(사진에 적힌 환자 이름·병원·약국 정보가 함께 담길 수 있음), 대화 기록과 함께 저장

3. 민감정보 고지
위 항목 중 상병·처방·복약 정보와 채팅에 올린 사진은 건강에 관한 정보로서 민감정보에 해당합니다.

4. 보유·이용 기간
위 정보는 U-Fill 서비스 이용이 이어지는 동안 보관됩니다(회원 탈퇴 시 지체 없이 파기). 심평원 파일 원본·비밀번호(생년월일)는 브라우저에서만 처리하고 서버에 저장하지 않습니다. 약 봉투 화면에 올린 사진 원본과 사진에서 읽은 글자 전체(환자 이름·병원·약국 정보 포함)는 저장하지 않으며, 서비스 이용에 필요한 복약 정보만 계속 저장·이용합니다. AI 채팅에 올린 사진은 원본이 아니라 보기용으로 줄인 사진만 대화와 함께 저장하며, 그 대화를 지우거나 동의를 철회하거나 회원 탈퇴하면 함께 삭제합니다.

5. 동의 거부 및 철회
동의를 거부할 수 있으며, 거부 시 진료정보 가져오기, 약 봉투 사진 결과 자동 저장, AI 채팅 사진 분석을 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보와 채팅에 올린 사진을 삭제합니다. 동의 내용이 바뀌면 새 버전에 다시 동의해야 합니다.

시행일: 2026년 12월 16일 / U-Fill (수업 프로젝트)"#
                .to_string(),
            caution_key: "동의 거부 및 철회".to_string(),
            caution_text: "언제든 동의를 거부하거나 철회할 수 있습니다. 거부 시 진료정보 가져오기, 약 봉투 사진 결과 자동 저장, AI 채팅 사진 분석을 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보와 채팅에 올린 사진을 모두 삭제합니다."
                .to_string(),
        },
        // 2026-12-29: 알약·약봉투 검색 화면에서 분석한 사진(보기용으로 줄인 사진)도 저장 — 1·2·3·4·5번과 주의 문구가 바뀜
        ConsentForm {
            key: "health_info".to_string(),
            version: "2026-12-29".to_string(),
            title: "민감정보(건강정보) 수집·이용 동의서".to_string(),
            intro: "이 동의는 일회성 승인이 아니라 U-Fill을 사용하는 동안 계속 유효하며, 철회하기 전까지 유지됩니다."
                .to_string(),
            text: r#"U-Fill은 「개인정보 보호법」 제23조에 따라 아래와 같이 민감정보를 수집·이용합니다.

1. 수집·이용 목적
U-Fill을 사용하는 동안 아래 목적으로 건강정보를 계속 수집·이용합니다: 복약 내역 등록·조회(심평원 진료정보 가져오기, 약 봉투 사진), 하루 복용 일정 정리, 병용금기·효능군중복 경고, 복용 요약 제공, AI 채팅에서 어떤 사진으로 질문했는지 다시 보기, 약 봉투·알약 사진 분석 기록 보관. 서비스 이용 중 새로 등록·가져오는 기록은 같은 목적을 위해 별도 동의 없이 계속 수집·이용됩니다.

2. 수집 항목
- 심평원 진료정보: 진료일자, 진료기관·진료과, 입원·외래 구분, 주상병코드·주상병명, 내원일수, 진료비(총액·혜택액·본인부담액), 처방·조제 약품명·성분명, 1회 투약량, 1일 투여횟수, 총 투약일수
- 약 봉투 사진: 사진에서 읽은 약 이름, 복용방법(1회 양·하루 횟수·일수·복용 시간), 조제일자
- 약 봉투·알약 사진 화면에서 분석한 사진: 보기용으로 줄인 사진(약 봉투 사진에는 환자 이름·병원·약국 정보가 함께 담길 수 있음)
- AI 채팅에 올린 사진: 보기용으로 줄인 사진(사진에 적힌 환자 이름·병원·약국 정보가 함께 담길 수 있음), 대화 기록과 함께 저장

3. 민감정보 고지
위 항목 중 상병·처방·복약 정보와 분석·채팅에 올린 사진은 건강에 관한 정보로서 민감정보에 해당합니다.

4. 보유·이용 기간
위 정보는 U-Fill 서비스 이용이 이어지는 동안 보관됩니다(회원 탈퇴 시 지체 없이 파기). 심평원 파일 원본·비밀번호(생년월일)는 브라우저에서만 처리하고 서버에 저장하지 않습니다. 약 봉투·알약 사진 화면과 AI 채팅에 올린 사진은 원본이 아니라 보기용으로 줄인 사진만 저장하고, 사진에서 읽은 글자 전체(환자 이름·병원·약국 정보 포함)는 저장하지 않습니다. 저장한 사진은 동의를 철회하거나 회원 탈퇴하면 함께 삭제하며, 채팅에 올린 사진은 그 대화를 지울 때도 삭제합니다.

5. 동의 거부 및 철회
동의를 거부할 수 있으며, 거부 시 진료정보 가져오기, 약 봉투·알약 사진 분석, AI 채팅 사진 분석을 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보와 분석·채팅에 올린 사진을 삭제합니다. 동의 내용이 바뀌면 새 버전에 다시 동의해야 합니다.

시행일: 2026년 12월 29일 / U-Fill (수업 프로젝트)"#
                .to_string(),
            caution_key: "동의 거부 및 철회".to_string(),
            caution_text: "언제든 동의를 거부하거나 철회할 수 있습니다. 거부 시 진료정보 가져오기, 약 봉투·알약 사진 분석, AI 채팅 사진 분석을 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보와 분석·채팅에 올린 사진을 모두 삭제합니다."
                .to_string(),
        },
    ]
}

/// 동의서 전문 저장소 인터페이스. 키마다 가장 새 버전을 돌려준다.
pub trait ConsentFormsRepository {
    fn get(&self, consent_key: &str) -> Option<ConsentForm>;
}

/// mock 저장소. 씨앗으로 시작하며 서버를 재시작하면 초기화된다.
#[derive(Debug)]
pub struct InMemoryConsentFormsRepository {
    items: Vec<ConsentForm>,
}

impl InMemoryConsentFormsRepository {
    /// 씨앗 동의서로 시작한다.
    pub fn new() -> Self {
        Self {
            items: seed_forms(),
        }
    }

    /// 지정한 목록으로 시작한다 (`seed is not None` 자리).
    pub fn with_seed(seed: Vec<ConsentForm>) -> Self {
        Self { items: seed }
    }
}

impl Default for InMemoryConsentFormsRepository {
    fn default() -> Self {
        Self::new()
    }
}

impl ConsentFormsRepository for InMemoryConsentFormsRepository {
    fn get(&self, consent_key: &str) -> Option<ConsentForm> {
        self.items
            .iter()
            .filter(|f| f.key == consent_key)
            .max_by(|a, b| a.version.cmp(&b.version))
            .cloned()
    }
}

/// DB 행 모양 (`consent_forms` 테이블). 본문 칸은 `or ""`와 같이 NULL을 빈 글자로 둔다.
struct ConsentFormRow {
    consent_key: String,
    version: String,
    title: String,
    intro: Option<String>,
    text: Option<String>,
    caution_key: Option<String>,
    caution_text: Option<String>,
}

impl ConsentFormRow {
    /// 행을 스키마로 바꾼다 (NULL은 빈 글자로 둔다).
    fn into_schema(self) -> ConsentForm {
        ConsentForm {
            key: self.consent_key,
            version: self.version,
            title: self.title,
            intro: self.intro.unwrap_or_default(),
            text: self.text.unwrap_or_default(),
            caution_key: self.caution_key.unwrap_or_default(),
            caution_text: self.caution_text.unwrap_or_default(),
        }
    }
}

/// `consent_forms` 테이블 저장소.
pub struct SqlConsentFormsRepository {
    pool: sqlx::PgPool,
}

impl SqlConsentFormsRepository {
    /// 연결 풀을 받아 저장소를 만든다.
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }

    /// 키의 가장 새 버전을 찾는다. 없으면 `Ok(None)`이다.
    pub async fn get(
        &self,
        consent_key: &str,
    ) -> Result<Option<ConsentForm>, crate::db::RepoError> {
        let row = sqlx::query_as!(
            ConsentFormRow,
            r#"SELECT consent_key, version, title, intro, text, caution_key, caution_text
               FROM consent_forms WHERE consent_key = $1
               ORDER BY version DESC LIMIT 1"#,
            consent_key
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(row.map(ConsentFormRow::into_schema))
    }
}
