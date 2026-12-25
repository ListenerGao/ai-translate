mod cache;
mod http;
mod model;
mod queue;
mod storage;

#[tokio::main]
async fn main() {
    if let Err(message) = http::serve().await {
        eprintln!("{message}");
        std::process::exit(1);
    }
}
