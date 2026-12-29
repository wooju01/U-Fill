//! 식약처 낱알식별 전체를 pill_identities에 받는다. 멈춘 쪽은 --start-page로 이어서.
//! Python `backend/scripts/ingest_pill_id.py`와 같다.
const USAGE: &str = "사용법: ingest_pill_id [--start-page 쪽]\n\n낱알식별 정보를 적재한다 (약 하나씩 커밋하므로 중단 뒤 이어서 할 수 있다).\n\n  --start-page 쪽  시작 페이지 (중단 뒤 이어하기)\n  --help, -h       이 도움말";

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if ufill::ingest::print_help_if_requested(&args, USAGE) {
        return;
    }
    let settings = ufill::config::Settings::from_env().unwrap_or_else(|err| {
        eprintln!("종료: {err}");
        std::process::exit(1);
    });
    if let Err(err) = ufill::ingest::run_pill_id(&settings, &args).await {
        eprintln!("종료 [{}]: {}", err.code, err.message);
        std::process::exit(1);
    }
}
