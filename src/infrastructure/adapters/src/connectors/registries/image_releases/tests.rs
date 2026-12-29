use super::*;
use axum::{
    Router,
    http::{HeaderMap, Uri},
    response::{IntoResponse, Response},
};
use std::sync::atomic::AtomicUsize;

fn image(version: &str, revision: &str) -> ImageMetadataRecord {
    ImageMetadataRecord::bounded(version, "https://github.com/acme/app.git", revision).unwrap()
}
fn registry() -> ImageUpdateRegistry {
    ImageUpdateRegistry {
        id: Uuid::nil(),
        host: "ghcr.io".into(),
        namespace: None,
        revision: "anonymous".into(),
    }
}

async fn fixture(
    replies: impl Fn(usize, Uri, HeaderMap) -> Response + Clone + Send + Sync + 'static,
) -> (ReleaseCache, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let app = Router::new().fallback(move |uri: Uri, headers: HeaderMap| {
        assert!(!headers.contains_key(header::AUTHORIZATION));
        let result = replies(count.fetch_add(1, Ordering::SeqCst), uri, headers);
        async move { result }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = Some(format!("http://{}/repos", listener.local_addr().unwrap()));
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (
        ReleaseCache {
            endpoint,
            ..Default::default()
        },
        calls,
        task,
    )
}

fn page(repo: &str, tag: &str, body: &str) -> Response {
    (
        [("ETag", "\"release\"")],
        axum::Json(serde_json::json!({
            "html_url":format!("https://github.com/{repo}/releases/tag/{tag}"),
            "tag_name":tag, "draft":false,"target_commitish":"main","body":body
        })),
    )
        .into_response()
}

fn git_ref(tag: &str, kind: &str, sha: &str) -> Response {
    axum::Json(
        serde_json::json!({"ref":format!("refs/tags/{tag}"), "object": {
            "type":kind, "sha":sha.repeat(40), "url":"https://ignored.invalid/object"
        }}),
    )
    .into_response()
}

#[tokio::test]
async fn verifies_annotated_tags_by_object_id_and_never_uses_an_embedded_url() {
    let (cache, calls, task) = fixture(|_, uri, _| match uri.path() {
        "/repos/acme/app/releases/tags/v2.0" => page("acme/app", "v2.0", "Changes"),
        "/repos/acme/app/git/ref/tags/v2.0" => git_ref("v2.0", "tag", "b"),
        path if path == format!("/repos/acme/app/git/tags/{}", "b".repeat(40)) => {
            axum::Json(serde_json::json!({
                "sha": "b".repeat(40),
                "object": {"type":"commit", "sha":"a".repeat(40)}
            }))
            .into_response()
        }
        _ => panic!("unexpected lookup {uri}"),
    })
    .await;
    assert!(
        cache
            .find(&registry(), &image("v2.0", &"a".repeat(40)))
            .await
            .is_some()
    );
    assert!(
        cache
            .find(&registry(), &image("v2.0", &"b".repeat(40)))
            .await
            .is_none()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    task.abort();
}

#[tokio::test]
async fn coalesces_misses_and_hits_checks_the_actual_tag_and_scopes_revisions() {
    let (cache, calls, task) = fixture(|_, uri, _| match uri.path() {
        "/repos/acme/app/releases/tags/1.2.3" => StatusCode::NOT_FOUND.into_response(),
        "/repos/acme/app/releases/tags/v1.2.3" => page("acme/app", "v1.2.3", "Changes"),
        "/repos/acme/app/git/ref/tags/v1.2.3" => git_ref("v1.2.3", "commit", "a"),
        _ => panic!("unexpected lookup {uri}"),
    })
    .await;
    let mut scope = registry();
    let candidate = image("1.2.3", &"a".repeat(40));
    let (a, b) = tokio::join!(
        cache.find(&scope, &candidate),
        cache.find(&scope, &candidate)
    );
    assert_eq!(a, b);
    assert_eq!(a.unwrap().tag, "v1.2.3");
    // Neither a .git suffix nor the leading-v fallback may turn a known
    // revision mismatch into an unverified link.
    use citadel_platforms::image_updates::ImageMetadata;
    let evidence = ImageMetadata {
        labels: ImageMetadataRecord::bounded("1.2.3", "https://github.com/acme/app", ""),
        manifest: Some(image("v1.2.3", &"b".repeat(40))),
        ..Default::default()
    };
    let mismatch =
        super::super::image_versions::release_candidate(&ImageMetadata::default(), &evidence)
            .unwrap();
    assert_eq!(mismatch.version, "1.2.3");
    assert!(cache.find(&scope, &mismatch).await.is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    scope.revision = "changed".into();
    assert!(cache.find(&scope, &candidate).await.is_some());
    assert_eq!(calls.load(Ordering::SeqCst), 6);
    task.abort();
}

#[tokio::test]
async fn concurrent_failures_are_shared_but_later_checks_can_retry() {
    let (cache, calls, task) = fixture(|n, uri, _| match (n, uri.path()) {
        (0, "/repos/acme/app/releases/tags/1.2") => StatusCode::BAD_GATEWAY.into_response(),
        (1, "/repos/acme/app/releases/tags/1.2") => page("acme/app", "1.2", "Changes"),
        (2, "/repos/acme/app/git/ref/tags/1.2") => StatusCode::BAD_GATEWAY.into_response(),
        (3, "/repos/acme/app/git/ref/tags/1.2") => git_ref("1.2", "commit", "a"),
        _ => panic!("unexpected lookup {uri}"),
    })
    .await;
    let scope = registry();
    let candidate = image("1.2", &"a".repeat(40));
    for expected in [1, 3] {
        let results = tokio::join!(
            cache.find(&scope, &candidate),
            cache.find(&scope, &candidate)
        );
        assert_eq!(results, (None, None));
        assert_eq!(calls.load(Ordering::SeqCst), expected);
    }
    assert!(cache.find(&scope, &candidate).await.is_some());
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    task.abort();
}

#[tokio::test]
async fn missing_or_unrelated_references_never_verify_a_release() {
    let (cache, calls, task) = fixture(|_, uri, _| match uri.path() {
        "/repos/acme/app/releases/tags/1.2" => page("acme/app", "1.2", "Changes"),
        "/repos/acme/app/git/ref/tags/1.2" => StatusCode::NOT_FOUND.into_response(),
        "/repos/acme/app/releases/tags/1.3" => page("acme/app", "1.3", "Changes"),
        "/repos/acme/app/git/ref/tags/1.3" => git_ref("1.4", "commit", "a"),
        _ => panic!("unexpected lookup {uri}"),
    })
    .await;
    let scope = registry();
    for version in ["1.2", "1.2", "1.3"] {
        assert!(
            cache
                .find(&scope, &image(version, &"a".repeat(40)))
                .await
                .is_none()
        );
    }
    // Exact tag and repository suffice for a separate, unrevisioned image.
    assert!(cache.find(&scope, &image("1.2", "")).await.is_some());
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    task.abort();
}

#[tokio::test]
async fn revalidates_the_exact_cached_release_and_omits_empty_or_unrelated_pages() {
    let (cache, calls, task) = fixture(|n, _, headers| match n {
        0 => page("acme/app", "v1.0", "Published notes"),
        1 => {
            assert_eq!(headers[header::IF_NONE_MATCH], "\"release\"");
            StatusCode::NOT_MODIFIED.into_response()
        }
        2 => page("other/app", "v1.1", "Notes"),
        3 => page("acme/app", "v9.0", "Notes"),
        4 => page("acme/app", "v1.3", " "),
        5 => page("acme/app", "v1.4", "v1.4"),
        6 => page("acme/app", "v1.5", &"x".repeat(256 * 1024)),
        7 => axum::response::Redirect::temporary("/elsewhere").into_response(),
        _ => panic!("unexpected alternate lookup"),
    })
    .await;
    let scope = registry();
    let release = cache.find(&scope, &image("v1.0", "")).await.unwrap();
    let key = (
        scope.id,
        scope.revision.clone(),
        release.repository.clone(),
        release.tag.clone(),
    );
    cache.slot(key).unwrap().lock().await.until = None;
    assert_eq!(cache.find(&scope, &image("v1.0", "")).await, Some(release));
    for n in 1..=6 {
        assert!(
            cache
                .find(&scope, &image(&format!("v1.{n}"), ""))
                .await
                .is_none()
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 8);
    task.abort();
}

#[tokio::test]
async fn honors_reset_on_throttling_without_a_remaining_counter() {
    let reset = chrono::Utc::now().timestamp() + 1200;
    let (cache, _, task) = fixture(move |_, _, _| {
        (
            StatusCode::FORBIDDEN,
            [("x-ratelimit-reset", reset.to_string())],
        )
            .into_response()
    })
    .await;
    assert!(cache.find(&registry(), &image("1.2.3", "")).await.is_none());
    assert_eq!(cache.retry_at.load(Ordering::Relaxed), reset);
    task.abort();
}

#[tokio::test]
async fn throttling_stops_other_workloads_and_never_tries_the_alternate_tag() {
    let (cache, calls, task) = fixture(|_, _, _| {
        (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "300")]).into_response()
    })
    .await;
    let scope = registry();
    assert!(cache.find(&scope, &image("1.2.3", "")).await.is_none());
    let mut other = scope.clone();
    other.id = Uuid::now_v7();
    assert!(cache.find(&other, &image("1.2.4", "")).await.is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(cache.retry_at.load(Ordering::Relaxed) >= chrono::Utc::now().timestamp() + 290);
    task.abort();
}
