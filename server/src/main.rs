use nico_server::{router, Registry};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let port: u16 = std::env::var("PORT")
        .unwrap_or_else(|_| "3000".into())
        .parse()?;
    let public_url =
        std::env::var("NICO_PUBLIC_URL").unwrap_or_else(|_| format!("http://localhost:{port}"));
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    println!("Nico Slide listening on 0.0.0.0:{port}");
    axum::serve(listener, router(Registry::new(public_url)))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
