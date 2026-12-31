use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use tracing_subscriber::EnvFilter;
use ufill::{
    app::build_router,
    config::{Settings, startup_warnings},
    state::AppState,
};

#[tokio::main]
async fn main() {
    let settings = Settings::from_env().unwrap_or_else(|err| {
        eprintln!("종료: {err}");
        std::process::exit(1);
    });

    let filter =
        EnvFilter::try_new(settings.log_level.clone()).unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    for warning in startup_warnings(&settings) {
        tracing::warn!("{warning}");
    }

    // mock DB 모드면 풀 없이 메모리 저장소로, 실DB 모드면 연결 풀을 만든다.
    let state = if settings.use_mock_db {
        AppState::new_mock(settings)
    } else {
        let pool = ufill::db::connect(&settings.database_url, settings.db_max_connections)
            .await
            .unwrap_or_else(|err| {
                eprintln!("종료: DB에 붙지 못했습니다: {err}");
                std::process::exit(1);
            });
        AppState {
            photo_gate: std::sync::Arc::new(ufill::photo_gate::PhotoGate::from_settings(&settings)),
            settings,
            pool: Some(pool),
            mem: std::sync::Arc::new(ufill::state::MemRepos::new()),
            rate_limiter: std::sync::Arc::new(ufill::rate_limit::RateLimiter::new()),
            chat_jobs: std::sync::Arc::new(ufill::services::chat_jobs::ChatJobs::default()),
        }
    };
    // 서버가 다시 켜지면 만들던 답은 이어 갈 수 없으므로 error로 바꾼다
    // (Python `lifespan`의 `fail_interrupted_answers`와 같다). mock DB는
    // 메모리에만 있어 정리할 것이 없다.
    if !state.settings.use_mock_db
        && let Some(pool) = &state.pool
    {
        let changed =
            ufill::repositories::chat_history::SqlChatHistoryRepository::new(pool.clone())
                .fail_pending()
                .await
                .unwrap_or(0);
        if changed > 0 {
            tracing::warn!("서버가 다시 켜져 중단된 답변 {changed}건을 error로 바꿨습니다");
        }
    }
    let repo_root = ufill::config::find_dotenv().and_then(|p| {
        let dir = p.parent()?;
        let root = if dir.ends_with("backend") {
            dir.parent()?
        } else {
            dir
        };
        Some(root.to_path_buf())
    });
    // 시작 때 꺼져 있는 llama 서버를 띄우고 모델 조절·미리 올리기는 뒤에서
    // (Python `lifespan`의 `autostart` 자리. 서빙은 모델 준비와 무관하게 바로 시작한다).
    if let Some(root) = &repo_root {
        let paths = ufill::llm_server::paths(root);
        let msg = ufill::llm_server::autostart(&state.settings, &paths, false).await;
        tracing::info!("llama 자동 실행: {msg}");
    }
    // llama 서버 지켜보기: 꺼지거나 멈추면 다시 켠다 (Python `lifespan`의 `watch`와 같다).
    // mock이면 빈 손잡이. 서버가 끝날 때 손잡이가 떨어지며 감시를 멈춘다.
    let _watch = repo_root
        .map(|root| ufill::llm_server::watch(&state.settings, &ufill::llm_server::paths(&root)));
    let app = build_router(state);

    // 모든 인터페이스에서 받는다 (localhost 헬스 확인 + LAN 프록시).
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 8000);
    tracing::info!("listening on {addr}");
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .unwrap_or_else(|err| {
            eprintln!("종료: 8000번 포트를 열 수 없습니다: {err}");
            std::process::exit(1);
        });
    axum::serve(listener, app).await.unwrap_or_else(|err| {
        eprintln!("종료: 서버 오류: {err}");
        std::process::exit(1);
    });
}
