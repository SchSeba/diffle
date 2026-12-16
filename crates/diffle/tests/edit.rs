use crate::common::server::TestServer;
use serde_json::json;

#[tokio::test]
async fn saves_worktree_text_and_refuses_stale_and_unlisted_paths() {
    let s = TestServer::start().await;
    assert_eq!(s.get("/api/edit?path=a.txt").await.json()["contents"], "a\n");
    let send = |path: &str, original: &str, contents: &str| {
        json!({ "path": path, "original": original, "contents": contents }).to_string()
    };
    let result = s.send("PUT", "/api/edit", &[], Some(send("a.txt", "a\n", "b\n"))).await;
    assert_eq!(result.status, 200, "{}", result.body);
    assert_eq!(std::fs::read_to_string(s.repo.path.join("a.txt")).unwrap(), "b\n");
    let stale = s.send("PUT", "/api/edit", &[], Some(send("a.txt", "a\n", "lost\n"))).await;
    assert_eq!(stale.status, 409);
    let outside = s.send("PUT", "/api/edit", &[], Some(send(".git/config", "", "lost"))).await;
    assert_eq!(outside.status, 400);
    assert_eq!(std::fs::read_to_string(s.repo.path.join("a.txt")).unwrap(), "b\n");
    s.close().await;
}

#[tokio::test]
async fn preserves_crlf_and_permissions() {
    let s = TestServer::start().await;
    s.repo.write("a.txt", "a\r\nb\r\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(s.repo.path.join("a.txt"), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let body = json!({ "path": "a.txt", "original": "a\r\nb\r\n", "contents": "x\ny\n" }).to_string();
    let result = s.send("PUT", "/api/edit", &[], Some(body)).await;
    assert_eq!(result.status, 200, "{}", result.body);
    assert_eq!(std::fs::read(s.repo.path.join("a.txt")).unwrap(), b"x\r\ny\r\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(s.repo.path.join("a.txt")).unwrap().permissions().mode() & 0o777, 0o755);
    }
    s.close().await;
}

#[tokio::test]
async fn refuses_writes_in_a_historical_review() {
    let s = TestServer::start().await;
    s.session.enter(crate::common::revspec(&["HEAD^!"])).await.unwrap();
    let body = json!({ "path": "a.txt", "original": "a\n", "contents": "changed\n" }).to_string();
    assert_eq!(s.send("PUT", "/api/edit", &[], Some(body)).await.status, 400);
    assert_eq!(std::fs::read_to_string(s.repo.path.join("a.txt")).unwrap(), "a\n");
    s.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn refuses_a_file_replaced_by_a_symlink() {
    use std::os::unix::fs::symlink;
    let s = TestServer::start().await;
    std::fs::remove_file(s.repo.path.join("a.txt")).unwrap();
    symlink(s.repo.path.join(".git/config"), s.repo.path.join("a.txt")).unwrap();
    let body = json!({ "path": "a.txt", "original": "a\n", "contents": "changed\n" }).to_string();
    assert_eq!(s.send("PUT", "/api/edit", &[], Some(body)).await.status, 400);
    s.close().await;
}
