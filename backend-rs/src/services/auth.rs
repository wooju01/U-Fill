//! 가입·로그인·로그아웃·탈퇴. Python `services/auth.py`의 대응이다.

use chrono::Utc;

use crate::{
    auth as auth_core,
    errors::AppError,
    schemas::auth::{User, UserPublic, WithdrawAccountResponse},
    services::repos::{CareVisits, ChatHistory, Consents, DateMemos, Medications, Sessions, Users},
};

/// 저장한 사용자를 바깥 모양으로 바꾼다.
fn public_of(user: &User) -> UserPublic {
    UserPublic {
        id: user.id,
        login_id: user.login_id.clone(),
        nickname: user.nickname.clone(),
        created_at: user.created_at,
    }
}

/// 가입 신청. 신규·기존 ID를 구분하지 않고 항상 성공을 돌린다 (계정 열거 방지).
/// 이미 있는 아이디라도 해시를 한 번 돌려 시간 차이를 맞춘다.
/// 가입하면 `pending`이라 로그인은 승인 뒤에 된다. 비밀번호가 72바이트를 넘으면 422다.
pub async fn signup(
    users: &Users,
    login_id: &str,
    password: &str,
    nickname: Option<String>,
) -> Result<(), AppError> {
    if password.len() > 72 {
        // 스키마 검증을 우회해 직접 호출되는 경우를 위한 이중 방어 (bcrypt 72바이트 한계).
        return Err(AppError::password_too_long());
    }
    if users.get_by_login_id(login_id).await?.is_some() {
        // 거절 계정의 같은 ID 재신청도 여기서 막힌다 (똑같은 성공 응답).
        let _ = auth_core::hash_password(password);
        return Ok(());
    }
    let now = Utc::now();
    users
        .add(User {
            id: users.next_id().await?,
            login_id: login_id.to_string(),
            password_hash: auth_core::hash_password(password),
            nickname,
            created_at: now,
            status: "pending".to_string(),
            is_admin: false,
        })
        .await?;
    Ok(())
}

/// 로그인. 맞으면 사용자·토큰을 함께 돌린다.
/// 없는 계정도 해시를 한 번 돌려 시간 차이를 줄인다.
pub async fn login(
    users: &Users,
    login_id: &str,
    password: &str,
    secret_key: &str,
    expires_minutes: u64,
) -> Result<(UserPublic, String), AppError> {
    let user = users.get_by_login_id(login_id).await?;
    let Some(user) = user else {
        auth_core::verify_against_dummy(password);
        return Err(AppError::invalid_credentials());
    };
    if !auth_core::verify_password(password, &user.password_hash) {
        return Err(AppError::invalid_credentials());
    }
    // 승인 전에는 토큰 발급 자체를 막는다. 상태별 안내를 구분한다.
    if user.status == "pending" {
        return Err(AppError::pending_approval());
    }
    if user.status == "rejected" {
        return Err(AppError::account_rejected());
    }
    let sid = uuid::Uuid::new_v4().simple().to_string();
    let token = auth_core::create_access_token(
        &user.id.to_string(),
        &sid,
        secret_key,
        expires_minutes,
        None,
    );
    Ok((public_of(&user), token))
}

/// 로그아웃. 세션을 폐기한다.
pub async fn logout(sessions: &Sessions, sid: &str) -> Result<(), AppError> {
    sessions.revoke(sid).await
}

/// 회원탈퇴: 계정과 저장된 모든 사용자 정보(복약·진찰·메모·동의·대화)를 함께 지운다.
/// 서비스의 호출 순서와 같다.
/// 저장소 9개를 한 번에 지워야 해서 인자가 많다 (묶으면 호출부가 다 바뀐다).
#[allow(clippy::too_many_arguments)]
pub async fn withdraw_account(
    users: &Users,
    meds: &Medications,
    visits: &CareVisits,
    memos: &DateMemos,
    consents: &Consents,
    chat: &ChatHistory,
    sessions: &Sessions,
    user_id: i64,
    sid: &str,
) -> Result<WithdrawAccountResponse, AppError> {
    if users.get_by_id(user_id).await?.is_none() {
        return Err(AppError::not_found_msg("없는 계정이에요."));
    }
    let uid = user_id.to_string();
    let deleted_meds = meds.delete_all(&uid).await?;
    let deleted_visits = visits.delete_all(&uid).await?;
    let deleted_memos = memos.delete_all(&uid).await?;
    let deleted_consents = consents.delete_user(&uid).await?;
    let deleted_conversations = chat.delete_all_user(user_id).await?;
    sessions.revoke(sid).await?;
    users.delete(user_id).await?;
    Ok(WithdrawAccountResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        deleted_medications: deleted_meds,
        deleted_visits,
        deleted_memos,
        deleted_consents,
        deleted_conversations,
    })
}
