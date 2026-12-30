from scripts.rust_routes import registrations


def test_axum_combined_and_chained_methods() -> None:
    source = """
    Router::new()
        .route("/api/a", get(list).post(create))
        .route("/api/a/{key_id}", get(read).merge(delete(remove)).patch(update))
        .route("/api/b", get(show).layer(Extension(map.get("ignored"))))
        .layer(other.post("not a route"))
    """
    assert registrations(source) == {
        ("get", "/api/a"),
        ("post", "/api/a"),
        ("get", "/api/a/{}"),
        ("delete", "/api/a/{}"),
        ("patch", "/api/a/{}"),
        ("get", "/api/b"),
    }
