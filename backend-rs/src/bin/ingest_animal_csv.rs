//! 동물용 약 CSV → drugs 저장 → 청킹 → 임베딩. --no-embed면 저장만.
//! Python `backend/scripts/ingest_animal_csv.py`와 같다.
const USAGE: &str = "사용법: ingest_animal_csv <csv> [--no-embed] [--force] [--unlisted]\n\n동물용 약 CSV(농림축산검역본부 품목 등록현황)를 적재한다.\n\n  <csv>          CSV 파일 경로 (cp949·UTF-8 모두 읽기)\n  --no-embed     저장만 하고 임베딩은 하지 않음\n  --force        이미 저장된 약도 다시 저장 (임베딩도 다시)\n  --unlisted     2023 목록이 아닌 옛 파일: 새로 넣는 약을 '2023 허가 목록에 없음'으로 저장\n  --help, -h     이 도움말";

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
    if let Err(err) = ufill::ingest::run_animal_csv(&settings, &args).await {
        eprintln!("종료 [{}]: {}", err.code, err.message);
        std::process::exit(1);
    }
}
