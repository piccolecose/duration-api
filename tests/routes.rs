use axum::body::{to_bytes, Body};
use axum::extract::{DefaultBodyLimit, Path};
use axum::http::{header, Request, StatusCode};
use axum::routing::{get, post};
use axum::Router;
use durationapi::routes::{self, AppState};
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

const AUDIO: &str = "audio/suzume_no_tojimari.mp3";
const VIDEO: &str = "video/1416529-sd_640_360_30fps.mp4";
const SCORM_PLAIN: &str = "scorm/ContentPackagingSingleSCO_SCORM11.zip";
const SCORM_MEDIA: &str = "scorm/masteryscore_framed.zip";
const BOUNDARY: &str = "XBOUNDARY";

fn app() -> Router {
    let state = Arc::new(AppState {
        http_client: reqwest::Client::new(),
    });
    Router::new()
        .route("/health", get(routes::health))
        .route("/duration", post(routes::duration_json))
        .route("/duration/upload", post(routes::duration_multipart))
        .layer(DefaultBodyLimit::max(500 * 1024 * 1024))
        .with_state(state)
}

async fn serve_testfile(Path(path): Path<String>) -> (StatusCode, Vec<u8>) {
    match std::fs::read(format!("testfiles/{path}")) {
        Ok(bytes) => (StatusCode::OK, bytes),
        Err(_) => (StatusCode::NOT_FOUND, Vec::new()),
    }
}

async fn start_file_server() -> String {
    let router = Router::new().route("/*path", get(serve_testfile));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{addr}")
}

async fn send(request: Request<Body>) -> (StatusCode, Value) {
    let response = app().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn post_json(body: Value) -> (StatusCode, Value) {
    send(
        Request::post("/duration")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

enum Part<'a> {
    Text(&'a str, &'a str),
    File(&'a str, Vec<u8>),
}

async fn post_upload(parts: Vec<Part<'_>>) -> (StatusCode, Value) {
    let mut body = Vec::new();
    for part in parts {
        body.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
        match part {
            Part::Text(name, value) => body.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                    .as_bytes(),
            ),
            Part::File(filename, bytes) => {
                body.extend_from_slice(
                    format!(
                        "Content-Disposition: form-data; name=\"files\"; filename=\"{filename}\"\r\n\r\n"
                    )
                    .as_bytes(),
                );
                body.extend_from_slice(&bytes);
                body.extend_from_slice(b"\r\n");
            }
        }
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    send(
        Request::post("/duration/upload")
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={BOUNDARY}"),
            )
            .body(Body::from(body))
            .unwrap(),
    )
    .await
}

fn file(name: &str, testfile: &str) -> Part<'static> {
    let bytes = std::fs::read(format!("testfiles/{testfile}")).unwrap();
    Part::File(Box::leak(name.to_string().into_boxed_str()), bytes)
}

#[tokio::test]
async fn health_returns_ok() {
    let (status, body) = send(Request::get("/health").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({"status": "ok"}));
}

#[tokio::test]
async fn json_file_url_returns_duration() {
    let base = start_file_server().await;
    let (status, body) = post_json(json!({"fileUrl": format!("{base}/{AUDIO}")})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["duration"], "00:00:24");
}

#[tokio::test]
async fn json_file_url_honours_format() {
    let base = start_file_server().await;
    let (status, body) =
        post_json(json!({"fileUrl": format!("{base}/{AUDIO}?token=1"), "format": "MM:SS"})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["duration"], "00:24");

    let (_, body) =
        post_json(json!({"fileUrl": format!("{base}/{VIDEO}"), "format": "HH:MM"})).await;
    assert_eq!(body["duration"], "00:00");
}

#[tokio::test]
async fn json_file_url_scorm_returns_analysis() {
    let base = start_file_server().await;
    let (status, body) = post_json(json!({"fileUrl": format!("{base}/{SCORM_PLAIN}")})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["scormAnalysis"]["wordCount"].is_number());
    assert!(body["duration"].is_string());
}

#[tokio::test]
async fn json_file_url_scorm_with_media_uses_media_duration() {
    let base = start_file_server().await;
    let (status, body) = post_json(json!({"fileUrl": format!("{base}/{SCORM_MEDIA}")})).await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(body["duration"], "00:00:00");
    assert!(body["estimatedDuration"].is_string());
    assert!(body["scormAnalysis"].is_object());
}

#[tokio::test]
async fn json_files_list_sums_media_scorm_and_warns_on_unsupported() {
    let base = start_file_server().await;
    let (status, body) = post_json(json!({"files": [
        format!("{base}/{AUDIO}"),
        format!("{base}/{SCORM_MEDIA}"),
        format!("{base}/{SCORM_PLAIN}"),
        format!("{base}/scorm/RuntimeBasicCalls_SCORM12.zip"),
        format!("{base}/scorm/SequencingForcedSequential_SCORM20043rdEdition/XMLSchema.dtd"),
    ]}))
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["files"].as_array().unwrap().len() >= 5);
    assert!(body["estimatedDuration"].is_string());
    let warnings = body["warnings"].as_array().unwrap();
    assert!(warnings
        .iter()
        .any(|w| w.as_str().unwrap().contains("XMLSchema.dtd")));
}

#[tokio::test]
async fn json_files_list_of_media_has_no_warnings() {
    let base = start_file_server().await;
    let (status, body) = post_json(json!({
        "files": [format!("{base}/{AUDIO}"), format!("{base}/{VIDEO}")],
        "format": "MM:SS"
    }))
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["duration"], "00:36");
    assert_eq!(body["warnings"], json!([]));
    assert!(body.get("estimatedDuration").is_none());
}

#[tokio::test]
async fn json_empty_files_is_bad_request() {
    let (status, body) = post_json(json!({"files": []})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "No files provided");
}

#[tokio::test]
async fn json_without_file_fields_is_bad_request() {
    let (status, body) = post_json(json!({"format": "MM:SS"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body["error"],
        "Provide either 'fileUrl' or 'files' in the request body"
    );
}

#[tokio::test]
async fn json_download_not_found_is_bad_request() {
    let base = start_file_server().await;
    let (status, body) = post_json(json!({"fileUrl": format!("{base}/missing.mp3")})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"]
        .as_str()
        .unwrap()
        .contains("Failed to download"));
}

#[tokio::test]
async fn json_unreachable_host_is_internal_error() {
    let (status, body) = post_json(json!({"fileUrl": "http://127.0.0.1:1/a.mp3"})).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(body["error"]
        .as_str()
        .unwrap()
        .starts_with("Download error"));
}

#[tokio::test]
async fn json_unsupported_file_type_is_bad_request() {
    let base = start_file_server().await;
    let (status, body) = post_json(json!({
        "fileUrl": format!("{base}/scorm/SequencingForcedSequential_SCORM20043rdEdition/XMLSchema.dtd")
    }))
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].is_string());
}

#[tokio::test]
async fn upload_single_media_file() {
    let (status, body) = post_upload(vec![file("clip.mp3", AUDIO)]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["duration"], "00:00:24");
}

#[tokio::test]
async fn upload_honours_format_field() {
    let (status, body) =
        post_upload(vec![Part::Text("format", "MM:SS"), file("clip.mp3", AUDIO)]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["duration"], "00:24");
}

#[tokio::test]
async fn upload_single_scorm_without_media() {
    let (status, body) = post_upload(vec![file("course.zip", SCORM_PLAIN)]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["scormAnalysis"]["wordCount"].is_number());
}

#[tokio::test]
async fn upload_single_scorm_with_media() {
    let (status, body) = post_upload(vec![file("course.zip", SCORM_MEDIA)]).await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(body["duration"], "00:00:00");
    assert!(body["estimatedDuration"].is_string());
}

#[tokio::test]
async fn upload_single_scorm_with_multiple_media() {
    let (status, body) = post_upload(vec![file(
        "course.zip",
        "scorm/employee-health-and-wellness-sample-course-scorm12-0B2a3WZM.zip",
    )])
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["scormAnalysis"].is_object());
}

#[tokio::test]
async fn upload_multiple_files() {
    let (status, body) = post_upload(vec![
        file("a.mp3", AUDIO),
        file("b.mp4", VIDEO),
        file("course.zip", SCORM_MEDIA),
        file("notes.txt", AUDIO),
    ])
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["files"].as_array().unwrap().len() >= 4);
    assert!(body["estimatedDuration"].is_string());
    assert!(body["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w.as_str().unwrap().contains("notes.txt")));
}

#[tokio::test]
async fn upload_without_files_is_bad_request() {
    let (status, body) = post_upload(vec![Part::Text("format", "MM:SS")]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "No files uploaded");
}

#[tokio::test]
async fn upload_unsupported_type_is_bad_request() {
    let (status, body) = post_upload(vec![file("notes.txt", AUDIO)]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].is_string());
}

#[tokio::test]
async fn upload_malformed_multipart_is_bad_request() {
    let (status, body) = send(
        Request::post("/duration/upload")
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={BOUNDARY}"),
            )
            .body(Body::from("garbage"))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].is_string());
}
