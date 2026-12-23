use std::sync::{Arc, Mutex};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use nsbox::api::{EvalResult, Job, app};
use serde_json::{Value, json};
use tower::ServiceExt;

type Jobs = Arc<Mutex<Vec<Job>>>;

fn test_app() -> (Router, Jobs) {
    let jobs = Jobs::default();
    let seen = jobs.clone();
    let runner = Arc::new(move |job| {
        seen.lock().unwrap().push(job);
        Ok(EvalResult {
            stdout: "output".into(),
            returncode: Some(0),
            files: Vec::new(),
        })
    });
    (app(runner, 2, 10_000), jobs)
}

async fn send(
    method: &str,
    content_type: &str,
    body: String,
) -> (StatusCode, Option<String>, Value) {
    let request = Request::builder()
        .method(method)
        .uri("/eval")
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(body))
        .unwrap();
    let response = test_app().0.oneshot(request).await.unwrap();
    let status = response.status();
    let allow = response
        .headers()
        .get(header::ALLOW)
        .map(|value| value.to_str().unwrap().to_owned());
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        allow,
        serde_json::from_slice(&bytes).unwrap_or_default(),
    )
}

async fn post(body: Value) -> (StatusCode, Value) {
    let (status, _, body) = send("POST", "application/json; charset=utf-8", body.to_string()).await;
    (status, body)
}

#[tokio::test]
async fn valid_requests_return_the_result() {
    for body in [
        json!({"language": "python", "args": ["-c", "print('output')"]}),
        json!({"language": "python", "input": "print('hello')", "args": [""]}),
        json!({"language": "nodejs", "input": "console.log('hello')"}),
        json!({"language": "c#", "input": "class Program {}"}),
    ] {
        let expected = json!({"stdout": "output", "returncode": 0, "files": []});
        assert_eq!(post(body).await, (StatusCode::OK, expected));
    }
}

#[tokio::test]
async fn input_is_added_after_the_arguments() {
    for (body, expected) in [
        (json!({"language": "python", "input": "x"}), vec!["-c", "x"]),
        (json!({"language": "js", "input": "x"}), vec!["-e", "x"]),
        (json!({"language": "rs", "input": "x"}), vec!["rust", "x"]),
        (
            json!({"language": "py", "input": "x", "args": ["-m", "timeit"]}),
            vec!["-m", "timeit", "x"],
        ),
        (
            json!({"language": "py", "args": ["main.py"]}),
            vec!["main.py"],
        ),
    ] {
        let (app, jobs) = test_app();
        let request = Request::post("/eval")
            .body(Body::from(body.to_string()))
            .unwrap();
        assert_eq!(app.oneshot(request).await.unwrap().status(), StatusCode::OK);
        assert_eq!(jobs.lock().unwrap()[0].args, expected);
    }
}

#[tokio::test]
async fn invalid_requests_explain_the_problem() {
    for (body, description) in [
        (
            json!({"stuff": "foo"}),
            "{'stuff': 'foo'} is not valid under any of the given schemas",
        ),
        (json!([]), "[] is not of type 'object'"),
        (
            json!({"language": "python", "args": 400}),
            "400 is not of type 'array'",
        ),
        (
            json!({"language": "python", "args": [], "files": [215]}),
            "215 is not of type 'object'",
        ),
        (
            json!({"language": "python", "args": [], "files": [{}]}),
            "'path' is a required property",
        ),
    ] {
        let expected =
            json!({"title": "Request data failed validation", "description": description});
        assert_eq!(post(body).await, (StatusCode::BAD_REQUEST, expected));
    }

    let (status, body) = post(json!({"language": "cobol", "input": ""})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let description = body["description"].as_str().unwrap();
    assert!(description.starts_with("'cobol' is not one of ['bash', 'c', 'c#'"));

    let (status, _, body) = send("POST", "application/json", "{".into()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["title"], "Invalid JSON");
}

fn with_file(path: &str) -> Value {
    json!({"language": "python", "args": ["test.py"], "files": [{"path": path}]})
}

#[tokio::test]
async fn normal_file_paths_are_accepted() {
    for path in [
        "file.txt",
        "./0.jpg",
        "path/to/file",
        "folder/../hm",
        "folder/./to/./somewhere",
        "traversal/but/../not/beyond/../root",
        r"backslash\\okay",
        r"backslash\okay",
        "numbers/0123456789",
    ] {
        assert_eq!(post(with_file(path)).await.0, StatusCode::OK, "{path}");
    }
}

#[tokio::test]
async fn paths_outside_home_are_rejected() {
    for path in [
        "../secrets",
        "../../dir",
        "dir/../../secrets",
        "dir/var/../../../file",
    ] {
        let expected = json!({
            "title": "Request file is invalid",
            "description": format!("File path '{path}' may not traverse beyond root"),
        });
        assert_eq!(
            post(with_file(path)).await,
            (StatusCode::BAD_REQUEST, expected)
        );
    }
}

#[tokio::test]
async fn absolute_and_null_paths_fail_validation() {
    for path in [
        "/",
        "/etc",
        "/file.bin",
        r"etc/passwd\0",
        r"a\0b",
        r"\0",
        r"\\0",
        r"var/\0/path",
    ] {
        let (status, body) = post(with_file(path)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(body["title"], "Request data failed validation");
        let description = body["description"].as_str().unwrap();
        assert!(description.ends_with(r"does not match '^(?!/)(?!.*\\\\0).*$'"));
    }
}

#[tokio::test]
async fn other_content_types_are_rejected() {
    let (status, _, body) = send("POST", "application/xml", "{}".into()).await;
    let expected = json!({
        "title": "415 Unsupported Media Type",
        "description": "application/xml is an unsupported media type.",
    });
    assert_eq!(
        (status, body),
        (StatusCode::UNSUPPORTED_MEDIA_TYPE, expected)
    );
}

#[tokio::test]
async fn only_post_is_allowed() {
    let (status, _, body) = send("GET", "application/json", String::new()).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(body["title"], "405 Method Not Allowed");

    let (status, allow, _) = send("OPTIONS", "application/json", String::new()).await;
    assert_eq!((status, allow.as_deref()), (StatusCode::OK, Some("POST")));
}

#[tokio::test]
async fn oversized_bodies_are_rejected() {
    let body = json!({"language": "python", "input": "x".repeat(20_000)});
    assert_eq!(post(body).await.0, StatusCode::PAYLOAD_TOO_LARGE);
}
