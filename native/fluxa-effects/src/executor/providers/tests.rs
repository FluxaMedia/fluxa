use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;

fn serve(statuses: Vec<u16>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/sync/activities", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for status in statuses {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0; 2048];
            let _ = stream.read(&mut buffer);
            let body = "{\"ok\":true}";
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    url
}

fn get(statuses: Vec<u16>) -> Result<Value, String> {
    let url = serve(statuses);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let client = http_client()?;
        EffectExecutor::simkl_get(&client, &json!({"method": "GET", "url": url})).await
    })
}

#[test]
fn rate_limited_requests_are_retried() {
    assert_eq!(get(vec![429, 503, 200]).unwrap(), json!({"ok": true}));
}

#[test]
fn revoked_token_is_not_retried() {
    let error = get(vec![401]).unwrap_err();
    assert!(error.contains("sign in again"));
}

#[test]
fn gives_up_after_four_attempts() {
    assert!(get(vec![500, 500, 500, 500]).unwrap_err().contains("500"));
}

#[test]
fn trakt_pages_until_the_reported_page_count() {
    let headers = PageHeaders {
        page_count: Some(2),
        next_cursor: None,
    };
    let url = "https://api.trakt.tv/sync/progress/watched?extended=full,images&page=1&limit=250";
    let next = super::library::next_page(url, 2, &json!([]), &headers).unwrap();
    assert!(next.ends_with("limit=250&page=2"), "{next}");
    assert_eq!(
        super::library::next_page(url, 3, &json!([]), &headers),
        None
    );
}

#[test]
fn mdblist_follows_cursors_and_offsets() {
    let none = PageHeaders::default();
    let url = "https://api.mdblist.com/sync/watched?limit=1000";
    let body = json!({"pagination": {"next_cursor": "a b"}});
    let next = super::library::next_page(url, 2, &body, &none).unwrap();
    assert!(next.ends_with("limit=1000&cursor=a+b"), "{next}");

    let upnext = json!({"items": [], "limit": 100, "has_more": true});
    let next = super::library::next_page(url, 3, &upnext, &none).unwrap();
    assert!(next.ends_with("offset=200"), "{next}");

    let done = json!({"pagination": {"next_cursor": null}});
    assert_eq!(super::library::next_page(url, 2, &done, &none), None);
}

#[test]
fn anilist_chunks_are_joined_inside_the_collection() {
    let mut body = json!({"data": {"MediaListCollection": {"hasNextChunk": true, "lists": [1]}}});
    let plan = json!({"body": {"variables": {"chunk": 1}}});
    let next = super::library::next_chunk(&plan, 2, &body).unwrap();
    assert_eq!(next["body"]["variables"]["chunk"], 2);
    super::library::append_page(
        &mut body,
        &json!({"data": {"MediaListCollection": {"hasNextChunk": false, "lists": [2]}}}),
    );
    assert_eq!(body["data"]["MediaListCollection"]["lists"], json!([1, 2]));
}
