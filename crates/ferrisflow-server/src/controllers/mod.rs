pub mod ai;
pub mod content_views;
mod health;
pub mod plugins;
pub mod public;
pub mod secrets;
pub mod workflow;
pub mod users;

use crate::app_state::AppState;
use axum::Router;

/// Returns a Router with all entity controllers and health endpoint merged.
///
/// Built-in user administration is only mounted when internal authentication
/// is enabled; with OIDC enabled, users are managed by the identity provider.
pub fn routes() -> Router<AppState> {
    let router = Router::new()
        .route("/api/health", axum::routing::get(health::health))
        .route("/api/ai/workflow-chat", axum::routing::post(ai::workflow_chat))
        .route(
            "/api/ai/providers",
            axum::routing::get(ai::list_providers).post(ai::create_provider),
        )
        .route(
            "/api/ai/providers/{id}",
            axum::routing::put(ai::update_provider).delete(ai::delete_provider),
        )
        .merge(workflow::routes())
        .merge(plugins::routes())
        .merge(public::routes())
        .merge(secrets::routes())
        .merge(content_views::routes());
    if crate::auth::internal_auth_enabled() { router.merge(users::routes()) } else { router }
}
