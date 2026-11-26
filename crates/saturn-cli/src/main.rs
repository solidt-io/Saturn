use saturn_cli::cli::{Ctx, run};

#[tokio::main]
async fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let code = match run(argv, &Ctx::from_env(), &mut std::io::stdout()).await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("saturn: {e}");
            1
        }
    };
    std::process::exit(code);
}
