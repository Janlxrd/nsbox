use std::{io, sync::Arc, time::Instant};

use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Request, State, rejection::BytesRejection},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::{
    files::FileAttachment,
    languages::{self, Language},
    validate,
};

#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub language: Language,
    pub args: Vec<String>,
    pub files: Vec<FileAttachment>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EvalResult {
    pub stdout: String,
    pub returncode: Option<i32>,
    pub files: Vec<FileAttachment>,
}

pub type Runner = Arc<dyn Fn(Job) -> io::Result<EvalResult> + Send + Sync>;

#[derive(Clone)]
struct AppState {
    runner: Runner,
    slots: Arc<Semaphore>,
}

struct ApiError {
    status: StatusCode,
    title: Option<&'static str>,
    description: Option<String>,
}

impl ApiError {
    fn new(status: StatusCode) -> Self {
        Self {
            status,
            title: None,
            description: None,
        }
    }

    fn bad_request(title: &'static str, description: String) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            title: Some(title),
            description: Some(description),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let title = self
            .title
            .map_or_else(|| self.status.to_string(), Into::into);
        let mut body = json!({ "title": title });
        if let Some(description) = self.description {
            body["description"] = description.into();
        }
        json_response(self.status, &body)
    }
}

pub fn app(runner: Runner, workers: usize, max_body_size: usize) -> Router {
    let state = AppState {
        runner,
        slots: Arc::new(Semaphore::new(workers)),
    };
    let eval = post(eval)
        .options(|| async { [(header::ALLOW, "POST")] })
        .fallback(|| async {
            let error = ApiError::new(StatusCode::METHOD_NOT_ALLOWED);
            ([(header::ALLOW, "POST, OPTIONS")], error)
        });
    Router::new()
        .route("/eval", eval)
        .fallback(|| async { ApiError::new(StatusCode::NOT_FOUND) })
        .layer(DefaultBodyLimit::max(max_body_size))
        .layer(middleware::from_fn(log_request))
        .with_state(state)
}

async fn eval(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<Response, ApiError> {
    check_content_type(&headers)?;
    let body = body.map_err(|error| ApiError::new(error.status()))?;
    let job = parse_job(&body)?;
    drop(body);

    let internal = || ApiError::new(StatusCode::INTERNAL_SERVER_ERROR);
    let slot = state.slots.acquire_owned().await.map_err(|_| internal())?;
    let result = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        (state.runner)(job)
    })
    .await
    .map_err(io::Error::other)
    .flatten()
    .map_err(|error| {
        log::error!("Failed to process the request: {error}");
        internal()
    })?;

    let files: Vec<_> = result.files.iter().map(FileAttachment::to_json).collect();
    let body = json!({
        "stdout": result.stdout,
        "returncode": result.returncode,
        "files": files,
    });
    Ok(json_response(StatusCode::OK, &body))
}

fn check_content_type(headers: &HeaderMap) -> Result<(), ApiError> {
    let Some(value) = headers.get(header::CONTENT_TYPE) else {
        return Ok(());
    };
    let value = String::from_utf8_lossy(value.as_bytes());
    let essence = value.split(';').next().unwrap_or_default().trim();
    if essence.eq_ignore_ascii_case("application/json") {
        return Ok(());
    }
    Err(ApiError {
        description: Some(format!("{value} is an unsupported media type.")),
        ..ApiError::new(StatusCode::UNSUPPORTED_MEDIA_TYPE)
    })
}

fn parse_job(body: &[u8]) -> Result<Job, ApiError> {
    if body.is_empty() {
        let description = "Could not parse an empty JSON body".into();
        return Err(ApiError::bad_request("Invalid JSON", description));
    }
    let body: Value = serde_json::from_slice(body).map_err(|error| {
        let description = format!("Could not parse JSON body - {error}");
        ApiError::bad_request("Invalid JSON", description)
    })?;
    validate::eval_request(&body)
        .map_err(|error| ApiError::bad_request("Request data failed validation", error))?;

    let language = body["language"]
        .as_str()
        .and_then(languages::find)
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST))?;
    let mut args = match body["args"].as_array() {
        Some(args) => args
            .iter()
            .filter_map(Value::as_str)
            .map(Into::into)
            .collect(),
        None => vec![language.default_arg.to_owned()],
    };
    args.extend(body["input"].as_str().map(Into::into));
    let files = body["files"]
        .as_array()
        .into_iter()
        .flatten()
        .map(FileAttachment::from_json)
        .collect::<Result<_, _>>()
        .map_err(|error| ApiError::bad_request("Request file is invalid", error))?;
    Ok(Job {
        language,
        args,
        files,
    })
}

fn json_response(status: StatusCode, body: &Value) -> Response {
    let headers = [(header::CONTENT_TYPE, "application/json")];
    (status, headers, body.to_string()).into_response()
}

async fn log_request(request: Request, next: Next) -> Response {
    let started = Instant::now();
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let response = next.run(request).await;
    let seconds = started.elapsed().as_secs_f64();
    log::info!(
        "{method} {path} {} {seconds:.3}s",
        response.status().as_u16()
    );
    response
}
