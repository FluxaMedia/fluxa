mod support;

use std::path::Path;

use fluxa_streaming_engine::usenet_engine::{self, NntpServer, Settings, Stream, UsenetError};
use support::{Behaviour, Mock, PASSWORD, Post, USER};

const ARTICLE: usize = 3000;
const RAR: &str = "Pässwörd rar";
const SEVEN: &str = "Pässwörd 7z";

fn movie(len: usize) -> Vec<u8> {
    let mut data = plain(len);
    data[..4].copy_from_slice(&[0x1a, 0x45, 0xdf, 0xa3]);
    data
}

fn plain(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 131 + i / 257) as u8).collect()
}

fn fixture(path: &str) -> Vec<u8> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    std::fs::read(root.join(path)).unwrap()
}

fn rar_set(prefix: &str) -> Vec<(String, Vec<u8>)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rar");
    let mut names: Vec<String> = std::fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| {
            *name == format!("{prefix}.rar") || name.starts_with(&format!("{prefix}.part"))
        })
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|name| {
            let data = fixture(&format!("rar/{name}"));
            (name, data)
        })
        .collect()
}

fn split(archive: Vec<u8>, size: usize) -> Vec<(String, Vec<u8>)> {
    archive
        .chunks(size)
        .enumerate()
        .map(|(i, chunk)| (format!("Release.7z.{:03}", i + 1), chunk.to_vec()))
        .collect()
}

fn posted(files: Vec<(String, Vec<u8>)>, password: Option<&str>) -> Post {
    let mut post = support::post(&files, ARTICLE);
    if let Some(password) = password {
        let at = post.nzb.find("<file").unwrap();
        post.nzb.insert_str(
            at,
            &format!("<head><meta type=\"password\">{password}</meta></head>"),
        );
    }
    post
}

async fn open(post: Post) -> (Result<Stream, UsenetError>, Mock) {
    let mock = support::serve(post.articles, Behaviour::default(), 0).await;
    let server = NntpServer {
        host: "127.0.0.1".into(),
        port: mock.port,
        tls: false,
        username: USER.into(),
        password: PASSWORD.into(),
        connections: 4,
        trusted_fingerprint: None,
    };
    let stream = usenet_engine::open(post.nzb.as_bytes(), vec![server], Settings::default()).await;
    (stream, mock)
}

async fn fetch(url: &str, range: Option<(usize, usize)>) -> Result<Vec<u8>, reqwest::Error> {
    let mut request = reqwest::Client::new().get(url);
    if let Some((start, end)) = range {
        request = request.header("Range", format!("bytes={start}-{end}"));
    }
    let response = request.send().await?.error_for_status()?;
    Ok(response.bytes().await?.to_vec())
}

async fn plays(post: Post, expected: &[u8]) {
    let (stream, _mock) = open(post).await;
    let stream = stream.unwrap();
    let size = expected.len();
    assert_eq!(stream.size, size as u64);
    for (start, end) in [
        (size - 50, size - 1),
        (0, 40),
        (size / 2 - 5, size / 2 + 9000),
        (15, 16),
        (4097, 4097),
        (size / 3, size / 3 + 20_000),
    ] {
        let body = fetch(&stream.url, Some((start, end))).await.unwrap();
        assert!(
            body == expected[start..=end],
            "wrong bytes for {start}-{end}"
        );
    }
    assert!(fetch(&stream.url, None).await.unwrap() == expected);
}

#[tokio::test(flavor = "multi_thread")]
async fn password_protected_rar_sets_play() {
    let expected = movie(40_003);
    for set in ["p4", "p5", "hp4", "hp5", "vp4", "vp5", "vhp4", "vhp5"] {
        println!("{set}");
        plays(posted(rar_set(set), Some(RAR)), &expected).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn archives_without_the_right_password_are_refused() {
    for (files, password) in [
        (rar_set("p4"), None),
        (rar_set("p5"), Some("wrong")),
        (rar_set("p4"), Some("wrong")),
        (rar_set("hp4"), Some("wrong")),
        (rar_set("hp5"), Some("wrong")),
        (split(fixture("7z/aes.7z"), 8000), Some("wrong")),
        (split(fixture("7z/aes_hdr.7z"), 8000), Some("wrong")),
        (split(fixture("7z/aes_hdr.7z"), 8000), None),
    ] {
        let (stream, _mock) = open(posted(files, password)).await;
        assert_eq!(stream.err(), Some(UsenetError::Password), "{password:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn compressed_archives_are_reported_as_unsupported() {
    for (files, password) in [
        (rar_set("c4"), RAR),
        (rar_set("c5"), RAR),
        (split(fixture("7z/lzma.7z"), 8000), SEVEN),
    ] {
        let (stream, _mock) = open(posted(files, Some(password))).await;
        assert!(matches!(
            stream.err(),
            Some(UsenetError::UnsupportedArchive(_))
        ));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn stored_and_encrypted_7z_volumes_play() {
    let expected = movie(100_003);
    for name in ["store", "aes", "aes_hdr", "aes_solid"] {
        println!("{name}");
        let password = (name != "store").then_some(SEVEN);
        plays(
            posted(split(fixture(&format!("7z/{name}.7z")), 8000), password),
            &expected,
        )
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn rar_sets_inside_7z_play() {
    for name in ["nested_rar4", "nested_rar5"] {
        println!("{name}");
        let files = split(fixture(&format!("7z/{name}.7z")), 9000);
        let (stream, _mock) = open(posted(files.clone(), Some(SEVEN))).await;
        let size = stream.unwrap().size as usize;
        plays(posted(files, Some(SEVEN)), &plain(size)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rar_set_inside_a_rar_set_plays() {
    let expected = movie(90_000);
    let inner = support::rar_set(support::Rar::Rar5, "Some Movie.mkv", &expected, 20_000);
    let outer = support::rar_of_volumes(&inner, 30_000);
    plays(posted(outer, None), &expected).await;
}

fn single_file(data: &[u8]) -> Post {
    posted(vec![("Some Movie.mkv".into(), data.to_vec())], None)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_few_missing_articles_play_as_silence() {
    let data = movie(30 * ARTICLE);
    let mut post = single_file(&data);
    for part in [7, 8, 20] {
        post.articles
            .remove(&format!("file0.part{part}@mock.invalid"));
    }
    let mut expected = data.clone();
    expected[7 * ARTICLE..9 * ARTICLE].fill(0);
    expected[20 * ARTICLE..21 * ARTICLE].fill(0);
    let (stream, _mock) = open(post).await;
    let stream = stream.unwrap();
    assert!(fetch(&stream.url, None).await.unwrap() == expected);
    assert_eq!(stream.failure(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_gap_fails_the_stream() {
    let data = movie(30 * ARTICLE);
    let mut post = single_file(&data);
    for part in 10..14 {
        post.articles
            .remove(&format!("file0.part{part}@mock.invalid"));
    }
    let (stream, _mock) = open(post).await;
    let stream = stream.unwrap();
    assert!(fetch(&stream.url, None).await.is_err());
    assert!(matches!(
        stream.failure(),
        Some(UsenetError::MissingArticle(_))
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_release_missing_its_last_article_is_rejected_before_playback() {
    let data = movie(30 * ARTICLE);
    let mut post = single_file(&data);
    post.articles.remove("file0.part29@mock.invalid");
    let (stream, _mock) = open(post).await;
    assert!(matches!(stream.err(), Some(UsenetError::MissingArticle(_))));
}
