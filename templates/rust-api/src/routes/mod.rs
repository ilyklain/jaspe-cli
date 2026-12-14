mod health;
mod items;

use axum::Router;
use axum::routing::get;

use crate::state::AppState;

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health::check))
        .route("/items", get(items::list).post(items::create))
        .route("/items/{id}", get(items::show).delete(items::remove))
        .with_state(state)
}
