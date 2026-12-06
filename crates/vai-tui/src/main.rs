use std::process::ExitCode;

use vai_api::Client;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let client = match Client::from_env() {
        Ok(client) => client,
        Err(error) => {
            eprintln!("vai-tui: {error}");
            return ExitCode::FAILURE;
        }
    };
    match vai_tui::run(client).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("vai-tui: {error}");
            ExitCode::FAILURE
        }
    }
}
