//! 이미 저장된 사람 약의 빈 성분을 허가정보·DUR로 채운다.
//! Python `backend/scripts/backfill_ingredients.py`와 같다.
const USAGE: &str = "사용법: backfill_ingredients [--limit 수] [--workers 수]\n\n빈 성분(ingredients)을 허가정보·DUR에서 채운다. 한 건에 설명서 전문이 붙어 무거우니 나눠 돌린다.\n\n  --limit 수     조회할 약 수 (0이면 전체)\n  --workers 수   동시에 조회할 수 (공공 API에 무리가 가지 않게 작게)\n  --help, -h     이 도움말";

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
    if let Err(err) = ufill::ingest::run_backfill_ingredients(&settings, &args).await {
        eprintln!("종료 [{}]: {}", err.code, err.message);
        std::process::exit(1);
    }
}
