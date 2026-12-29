//! Small server of the tests, alone: `cargo run -p vibeflow-queue --features testing --example
//! small_redis -- 127.0.0.1:6399`. For trials only: nothing is saved.

#[tokio::main]
async fn main() {
    let addr = std::env::args().nth(1);
    let addr = addr.unwrap_or_else(|| "127.0.0.1:6399".into());
    let s = vibeflow_queue::testing::SmallRedis::start_with(&addr, None).await;
    println!("{}", s.url());
    std::future::pending::<()>().await;
}
