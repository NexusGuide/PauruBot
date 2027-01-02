use super::*;
use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode},
    routing::{get, post, put},
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
#[tokio::test]
async fn shared_login_refresh_and_legacy_fallback() {
    let count = Arc::new(AtomicUsize::new(0));
    let calls = count.clone();
    let router = Router::new()
    .route("/prefix/api/groups",get(||async{StatusCode::FORBIDDEN}))
    .route("/prefix/api/groups/simple",get(||async{Json(json!({"groups":[{"id":7,"name":"East","secret":"omit"},{"id":8},{}]}))}))
    .route("/prefix/api/admin-roles/simple", get(||async{StatusCode::NOT_FOUND}))
    .route("/prefix/api/admin-roles", get(|h:HeaderMap|async move{
        assert_eq!(h["authorization"],"Bearer 1");
        Json(json!({"roles":[{"id":1,"is_owner":true},{"id":2,"name":"Seller","private":"hidden"},{"id":3},{}]}))
    }))
        .route(
            "/prefix/api/admin/token",
            post(move |form: String| async move {
                assert!(form.contains("grant_type=password") && form.contains("password=a%26b"));
                Json(json!({"access_token":calls.fetch_add(1,Ordering::SeqCst).to_string()}))
            }),
        )
        .route(
            "/prefix/api/user/by-username/alice",
            put(|h: HeaderMap| async move {
                if h["authorization"] == "Bearer 0" {
                    StatusCode::UNAUTHORIZED
                } else {
                    StatusCode::METHOD_NOT_ALLOWED
                }
            }),
        )
        .route(
            "/prefix/api/user/alice",
            put(|h: HeaderMap, Json(body): Json<Value>| async move {
                assert_eq!(h["authorization"], "Bearer 1");
                assert_eq!(body, json!({"status":"disabled"}));
                Json(json!({"username":"alice","status":"disabled"}))
            }),
        )
        .route(
            "/prefix/api/user/by-username/bob",
            get(|| async { Json(json!({"username":"alice"})) }),
        )
        .route(
            "/prefix/api/user/by-username/denied",
            get(|| async { StatusCode::FORBIDDEN }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let panel = Arc::new(
        Panel::new(
            format!("http://mock.invalid:{}/prefix/", addr.port())
                .parse()
                .unwrap(),
            addr,
            Driver::Pasarguard { legacy: false },
            "admin".into(),
            "a&b".into(),
        )
        .unwrap(),
    );
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..8 {
        let panel = panel.clone();
        tasks.spawn(async move { panel.user("alice", Some(false)).await });
    }
    while let Some(r) = tasks.join_next().await {
        assert_eq!(r.unwrap().unwrap()["status"], "disabled");
    }
    assert_eq!(count.load(Ordering::SeqCst), 2);
    assert_eq!(panel.user("bob", None).await, Err(Error::InvalidResponse));
    assert_eq!(panel.user("denied", None).await, Err(Error::Http(403)));
    assert_eq!(panel.user("..", None).await, Err(Error::Config));
    assert_eq!(
        panel.groups().await.unwrap(),
        vec![
            json!({"id":"7","title":"East"}),
            json!({"id":"8","title":"8"})
        ]
    );
    assert_eq!(
        panel.admin_roles().await.unwrap(),
        vec![
            json!({"id":"2","title":"Seller"}),
            json!({"id":"3","title":"3"})
        ]
    );
    server.abort();
}
