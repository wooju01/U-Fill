//! 식약처 e약은요 API → drugs·drug_sections 저장 → 청킹 → 임베딩 → drug_chunks 저장.
//! Python `backend/scripts/ingest_e_drug.py`와 같다.
const USAGE: &str = "사용법: ingest_e_drug [--pages 수] [--start-page 쪽] [--rows 건수] [--name 제품명] [--force]\n\ne약은요 데이터를 적재하고 임베딩한다.\n\n  --pages 수       가져올 페이지 수 (0이면 전체)\n  --start-page 쪽  시작 페이지 (중단 뒤 이어하기)\n  --rows 건수      페이지당 건수 (최대 100)\n  --name 제품명    제품명 검색어 (API itemName)\n  --force          이미 저장된 약도 다시 임베딩\n  --help, -h       이 도움말";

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
    if let Err(err) = ufill::ingest::run_e_drug(&settings, &args).await {
        eprintln!("종료 [{}]: {}", err.code, err.message);
        std::process::exit(1);
    }
}
