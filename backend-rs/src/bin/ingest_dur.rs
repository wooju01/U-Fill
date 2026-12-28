//! 식약처 DUR 품목정보 → drugs 저장 → 청킹 → 임베딩. e약은요에 없는 약을 보강한다.
//! Python `backend/scripts/ingest_dur.py`와 같다.
const USAGE: &str = "사용법: ingest_dur [--pages 수] [--start-page 쪽] [--rows 건수] [--force]\n\n먼저 유형별 상세(임부금기·노인주의 등)를 모두 받아 둔 뒤 품목을 적재한다.\n\n  --pages 수       가져올 품목 페이지 수 (0이면 전체)\n  --start-page 쪽  시작 페이지 (중단 뒤 이어하기)\n  --rows 건수      페이지당 건수 (최대 100)\n  --force          이미 저장된 약도 다시 임베딩\n  --help, -h       이 도움말";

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
    if let Err(err) = ufill::ingest::run_dur(&settings, &args).await {
        eprintln!("종료 [{}]: {}", err.code, err.message);
        std::process::exit(1);
    }
}
