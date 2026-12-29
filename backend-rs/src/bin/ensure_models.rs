//! 백엔드 서버 실행 전 준비: ini 만들기 + llama 서버 켜기 + 모델 확인·받기.
//! Python `scripts/ensure_models.py`와 같다 (uv 서브프로세스 없이 직접 실행한다).
use std::path::PathBuf;

use ufill::{config::Settings, llm_server};

/// 현재 폴더에서 위로 올라가며 `models.jsonc`가 있는 저장소 맨 위를 찾는다.
fn find_root() -> PathBuf {
    let mut dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    loop {
        if dir.join("models.jsonc").is_file() {
            return dir;
        }
        match dir.parent() {
            Some(parent) => dir = parent.to_path_buf(),
            None => return dir,
        }
    }
}

#[tokio::main]
async fn main() {
    let root = find_root();
    let paths = llm_server::paths(&root);
    // `--presets-only`: ini만 다시 만든다 (CD용, models.local.jsonc 반영).
    // 설정이 필요 없어 `.env` 없이도 돈다.
    if std::env::args().any(|arg| arg == "--presets-only") {
        llm_server::sync_presets(&paths);
        println!("프리셋 동기화 끝: {}", paths.presets.display());
        return;
    }
    let settings = Settings::from_env().unwrap_or_else(|err| {
        eprintln!("종료: {err}");
        std::process::exit(1);
    });
    // ini 쓰기부터 모델 올리기까지 `ensure`가 한 번에 한다.
    let done = llm_server::ensure(&settings, &paths).await;
    println!("{done}");
}
