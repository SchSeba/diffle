use crate::common::server::TestServer;
use serde_json::json;

#[cfg(target_os = "linux")]
#[tokio::test]
async fn saves_worktree_text_and_refuses_stale_and_unlisted_paths() {
    let s = TestServer::start().await;
    let loaded = s.get("/api/edit?path=a.txt").await.json();
    assert_eq!(loaded["contents"], "a\n");
    let identity = loaded["identity"].as_str().unwrap().to_owned();
    let send = |path: &str, original: &str, contents: &str| {
        json!({ "path": path, "original": original, "identity": identity, "contents": contents }).to_string()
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

#[cfg(target_os = "linux")]
#[tokio::test]
async fn preserves_crlf_and_permissions() {
    let s = TestServer::start().await;
    s.repo.write("a.txt", "a\r\nb\r\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(s.repo.path.join("a.txt"), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    use std::os::unix::fs::MetadataExt;
    let before = std::fs::metadata(s.repo.path.join("a.txt")).unwrap();
    let identity = s.get("/api/edit?path=a.txt").await.json()["identity"].as_str().unwrap().to_owned();
    let body =
        json!({ "path": "a.txt", "identity": identity, "original": "a\r\nb\r\n", "contents": "x\ny\n" }).to_string();
    let result = s.send("PUT", "/api/edit", &[], Some(body)).await;
    assert_eq!(result.status, 200, "{}", result.body);
    assert_eq!(std::fs::read(s.repo.path.join("a.txt")).unwrap(), b"x\r\ny\r\n");
    let after = std::fs::metadata(s.repo.path.join("a.txt")).unwrap();
    assert_eq!((before.uid(), before.gid()), (after.uid(), after.gid()));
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
    let body = json!({ "path": "a.txt", "identity": "unused", "original": "a\n", "contents": "changed\n" }).to_string();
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
    let body = json!({ "path": "a.txt", "identity": "unused", "original": "a\n", "contents": "changed\n" }).to_string();
    assert_eq!(s.send("PUT", "/api/edit", &[], Some(body)).await.status, 400);
    s.close().await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn refuses_hard_links_and_extended_attributes() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let s = TestServer::start().await;
    let path = s.repo.path.join("a.txt");
    let identity = s.get("/api/edit?path=a.txt").await.json()["identity"].as_str().unwrap().to_owned();
    let body = json!({ "path": "a.txt", "identity": identity, "original": "a\n", "contents": "changed\n" }).to_string();
    std::fs::hard_link(&path, s.repo.path.join("linked.txt")).unwrap();
    let r = s.send("PUT", "/api/edit", &[], Some(body.clone())).await;
    assert_eq!(r.status, 400, "{}", r.body);
    assert!(r.body.contains("hard link"));
    std::fs::remove_file(s.repo.path.join("linked.txt")).unwrap();
    let name = CString::new("user.diffle-test").unwrap();
    let path_c = CString::new(path.as_os_str().as_bytes()).unwrap();
    let value = b"preserve";
    let result = unsafe { libc::setxattr(path_c.as_ptr(), name.as_ptr(), value.as_ptr().cast(), value.len(), 0) };
    assert_eq!(result, 0, "{}", std::io::Error::last_os_error());
    let identity = s.get("/api/edit?path=a.txt").await.json()["identity"].as_str().unwrap().to_owned();
    let body = json!({ "path": "a.txt", "identity": identity, "original": "a\n", "contents": "changed\n" }).to_string();
    let r = s.send("PUT", "/api/edit", &[], Some(body)).await;
    assert_eq!(r.status, 400, "{}", r.body);
    assert!(r.body.contains("extended attributes"));
    assert_eq!(std::fs::read_to_string(path).unwrap(), "a\n");
    s.close().await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn concurrent_saves_only_replace_the_expected_version_once() {
    let s = TestServer::start().await;
    let identity = s.get("/api/edit?path=a.txt").await.json()["identity"].as_str().unwrap().to_owned();
    let a = json!({ "path": "a.txt", "identity": identity, "original": "a\n", "contents": "first\n" }).to_string();
    let b = json!({ "path": "a.txt", "identity": identity, "original": "a\n", "contents": "second\n" }).to_string();
    let (a, b) = tokio::join!(s.send("PUT", "/api/edit", &[], Some(a)), s.send("PUT", "/api/edit", &[], Some(b)));
    let mut statuses = [a.status, b.status];
    statuses.sort();
    assert_eq!(statuses, [200, 409]);
    let contents = std::fs::read_to_string(s.repo.path.join("a.txt")).unwrap();
    assert!(contents == "first\n" || contents == "second\n");
    s.close().await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn refuses_replaced_file_even_when_bytes_match() {
    let s = TestServer::start().await;
    let identity = s.get("/api/edit?path=a.txt").await.json()["identity"].as_str().unwrap().to_owned();
    let replacement = s.repo.path.join("replacement");
    std::fs::write(&replacement, "a\n").unwrap();
    std::fs::rename(replacement, s.repo.path.join("a.txt")).unwrap();
    let body = json!({ "path": "a.txt", "identity": identity, "original": "a\n", "contents": "changed\n" }).to_string();
    assert_eq!(s.send("PUT", "/api/edit", &[], Some(body)).await.status, 409);
    assert_eq!(std::fs::read_to_string(s.repo.path.join("a.txt")).unwrap(), "a\n");
    s.close().await;
}
