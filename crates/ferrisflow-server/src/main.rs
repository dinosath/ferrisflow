use ferrisflow_core::{Core, OpenOptions};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().with_env_filter(EnvFilter::from_default_env()).init();
    let database_url = std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        concat!("sqlite://", env!("CARGO_MANIFEST_DIR"), "/ferris-workflow.db?mode=rwc").to_owned()
    });
    let core = Core::open(OpenOptions {
        database_url,
        seed_admin: ferrisflow::auth::internal_auth_enabled(),
    })
    .await
    .expect("failed to open the Ferrisflow data store");
    core.start_background();

    let mut api = ferrisflow::build_router(core);
    // Serve the built web app (`trunk build`) next to the API when asked to.
    if let Some(web_dir) = std::env::var_os("FERRISFLOW_WEB_DIR") {
        use tower_http::services::{ServeDir, ServeFile};
        let index = std::path::Path::new(&web_dir).join("index.html");
        api = api.fallback_service(ServeDir::new(&web_dir).fallback(ServeFile::new(index)));
    }
    let ip = std::env::var("IP").unwrap_or_else(|_| "0.0.0.0".to_owned());
    let port = std::env::var("PORT")
        .unwrap_or_else(|_| "8080".to_owned())
        .parse::<u16>()
        .expect("PORT must be a valid port number");
    let listener = tokio::net::TcpListener::bind((ip.as_str(), port))
        .await
        .expect("failed to bind server listener");
    axum::serve(listener, api).await.expect("server failed");
}
