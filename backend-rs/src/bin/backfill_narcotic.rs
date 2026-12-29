//! 이미 저장된 사람 약의 마약류 구분을 허가정보로 채운다.
//! Python `backend/scripts/backfill_narcotic.py`와 같다.
const USAGE: &str = "사용법: backfill_narcotic [--limit 수] [--workers 수]\n\n빈 마약류 구분(narcotic_kind)을 허가정보에서 채운다. 못 찾은 약은 NULL로 두어 다음 실행 때 다시 본다.\n\n  --limit 수     조회할 약 수 (0이면 전체)\n  --workers 수   동시에 조회할 수 (공공 API에 무리가 가지 않게 작게)\n  --help, -h     이 도움말";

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
    if let Err(err) = ufill::ingest::run_backfill_narcotic(&settings, &args).await {
        eprintln!("종료 [{}]: {}", err.code, err.message);
        std::process::exit(1);
    }
}
