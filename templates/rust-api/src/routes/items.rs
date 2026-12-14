use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;

use crate::state::{AppState, Item};

const MAX_NAME_LENGTH: usize = 120;

#[derive(Debug, Deserialize)]
pub struct NewItem {
    name: String,
}

fn problem(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

pub async fn list(State(state): State<AppState>) -> Json<Vec<Item>> {
    Json(state.list().await)
}

pub async fn show(State(state): State<AppState>, Path(id): Path<u64>) -> Response {
    match state.get(id).await {
        Some(item) => Json(item).into_response(),
        None => problem(StatusCode::NOT_FOUND, "item not found"),
    }
}

pub async fn create(State(state): State<AppState>, Json(body): Json<NewItem>) -> Response {
    let name = body.name.trim().to_string();
    if name.is_empty() || name.chars().count() > MAX_NAME_LENGTH {
        return problem(StatusCode::UNPROCESSABLE_ENTITY, "name must be 1 to 120 characters");
    }
    (StatusCode::CREATED, Json(state.create(name).await)).into_response()
}

pub async fn remove(State(state): State<AppState>, Path(id): Path<u64>) -> Response {
    if state.delete(id).await {
        StatusCode::NO_CONTENT.into_response()
    } else {
        problem(StatusCode::NOT_FOUND, "item not found")
    }
}
