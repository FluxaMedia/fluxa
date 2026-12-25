mod support;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use fluxa_streaming_engine::usenet_engine::{self, NntpServer, Settings, Stream, UsenetError};
use support::{Behaviour, Flood, Forged, Mock, Post, Rar, Refusal};

const ARTICLE: usize = 16 * 1024;

fn server(port: u16) -> NntpServer {
    NntpServer {
        host: "127.0.0.1".into(),
        port,
        tls: false,
        username: support::USER.into(),
        password: support::PASSWORD.into(),
        connections: 4,
        trusted_fingerprint: None,
    }
}

async fn open(post: Post, behaviour: Behaviour, settings: Settings) -> (Stream, Mock) {
    let mock = support::serve(post.articles, behaviour, 0).await;
    let stream = usenet_engine::open(post.nzb.as_bytes(), vec![server(mock.port)], settings)
        .await
        .unwrap();
    (stream, mock)
}

async fn fetch(url: &str, range: Option<String>) -> (u16, Vec<u8>) {
    let mut request = reqwest::Client::new().get(url);
    if let Some(range) = range {
        request = request.header("Range", range);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.bytes().await.unwrap().to_vec())
}

async fn check_seeks(stream: &Stream, data: &[u8], boundary: usize) {
    let size = data.len();
    assert_eq!(stream.size, size as u64);
    let spans = [
        (size - 100, size - 1),
        (0, 99),
        (size / 2 - 7, size / 2 + 40_000),
        (boundary - 3, boundary + 3),
        (ARTICLE - 1, ARTICLE),
        (size / 3, size / 3),
        (123, 70_000),
    ];
    for (start, end) in spans {
        let (status, body) = fetch(&stream.url, Some(format!("bytes={start}-{end}"))).await;
        assert_eq!(status, 206, "{start}-{end}");
        assert!(body == data[start..=end], "wrong bytes for {start}-{end}");
    }
    let (status, body) = fetch(&stream.url, Some("bytes=-333".into())).await;
    assert_eq!(status, 206);
    assert!(body == data[size - 333..]);
    let (status, body) = fetch(&stream.url, None).await;
    assert_eq!(status, 200);
    assert!(body == data);
    let (status, _) = fetch(&stream.url, Some(format!("bytes={size}-"))).await;
    assert_eq!(status, 416);
    let head = reqwest::Client::new()
        .head(&stream.url)
        .send()
        .await
        .unwrap();
    assert_eq!(head.status().as_u16(), 200);
    assert_eq!(head.headers()["content-length"], size.to_string().as_str());
}

#[tokio::test(flavor = "multi_thread")]
async fn plain_file_reads_and_seeks() {
    let data = support::payload(1_500_000, 7);
    let post = support::post(
        &[
            ("Some Movie.mkv".into(), data.clone()),
            ("Some Movie.nfo".into(), support::payload(500, 1)),
        ],
        ARTICLE,
    );
    let (stream, mock) = open(post, Behaviour::default(), Settings::default()).await;
    assert_eq!(stream.name, "Some Movie.mkv");
    assert_eq!(stream.articles_downloaded(), 2);
    check_seeks(&stream, &data, 40 * ARTICLE).await;
    assert!(mock.counters.peak.load(Ordering::SeqCst) <= 4);
}

#[tokio::test(flavor = "multi_thread")]
async fn rar5_set_reads_across_volumes_past_the_number_width_change() {
    let data = support::payload(150 * 20_000 - 1234, 9);
    let files = support::rar_set(Rar::Rar5, "Some Movie.mkv", &data, 20_000);
    let (stream, _mock) = open(
        support::post(&files, ARTICLE),
        Behaviour::default(),
        Settings::default(),
    )
    .await;
    assert_eq!(stream.name, "Some Movie.mkv");
    assert!(
        stream.articles_downloaded() < 16,
        "{} articles read before playback",
        stream.articles_downloaded()
    );
    check_seeks(&stream, &data, 100 * 20_000).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rar4_set_with_old_volume_names_reads_and_seeks() {
    let data = support::payload(900_000, 11);
    let files = support::rar_set(Rar::Rar4, "Some Movie.mkv", &data, 100_000);
    let (stream, _mock) = open(
        support::post(&files, ARTICLE),
        Behaviour::default(),
        Settings::default(),
    )
    .await;
    check_seeks(&stream, &data, 500_000).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cache_stays_within_budget_and_commands_are_pipelined() {
    let data = support::payload(2_000_000, 3);
    let post = support::post(&[("a.mkv".into(), data.clone())], ARTICLE);
    let settings = Settings {
        cache_bytes: 10 * ARTICLE,
        read_ahead: 16,
        pipeline: 4,
        ..Settings::default()
    };
    let behaviour = Behaviour {
        delay: Duration::from_millis(5),
        ..Behaviour::default()
    };
    let (stream, mock) = open(post, behaviour, settings).await;
    let (_, body) = fetch(&stream.url, None).await;
    assert!(body == data);
    assert!(stream.cached_bytes() <= 10 * ARTICLE);
    assert!(mock.counters.pipelined.load(Ordering::SeqCst) > 0);
    assert!(mock.counters.peak.load(Ordering::SeqCst) <= 4);
}

#[tokio::test(flavor = "multi_thread")]
async fn abandoned_read_ahead_is_not_downloaded() {
    let data = support::payload(3_000_000, 5);
    let post = support::post(&[("a.mkv".into(), data.clone())], ARTICLE);
    let total = post.articles.len();
    let behaviour = Behaviour {
        delay: Duration::from_millis(20),
        ..Behaviour::default()
    };
    let (stream, mock) = open(post, behaviour, Settings::default()).await;
    let mut response = reqwest::get(&stream.url).await.unwrap();
    response.chunk().await.unwrap();
    drop(response);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let asked = mock.counters.bodies.load(Ordering::SeqCst);
    assert!(asked < total, "asked for {asked} of {total}");
    let (_, body) = fetch(&stream.url, Some("bytes=2000000-2000099".into())).await;
    assert!(body == data[2_000_000..2_000_100]);
}

#[tokio::test(flavor = "multi_thread")]
async fn provider_connection_limit_below_the_setting_still_plays() {
    let data = support::payload(600_000, 13);
    let post = support::post(&[("a.mkv".into(), data.clone())], ARTICLE);
    let behaviour = Behaviour {
        max_connections: Some(2),
        delay: Duration::from_millis(5),
        ..Behaviour::default()
    };
    let (stream, mock) = open(post, behaviour, Settings::default()).await;
    let (_, body) = fetch(&stream.url, None).await;
    assert!(body == data);
    assert!(mock.counters.peak.load(Ordering::SeqCst) <= 2);
}

async fn plays_through(behaviour: Behaviour) -> Mock {
    let data = support::payload(600_000, 17);
    let post = support::post(&[("a.mkv".into(), data.clone())], ARTICLE);
    let (stream, mock) = open(post, behaviour, Settings::default()).await;
    let (_, body) = fetch(&stream.url, None).await;
    assert!(body == data);
    mock
}

#[tokio::test(flavor = "multi_thread")]
async fn connection_limit_reported_at_login_is_not_a_bad_password() {
    plays_through(Behaviour {
        max_connections: Some(2),
        refusal: Refusal::Login481,
        delay: Duration::from_millis(5),
        ..Behaviour::default()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn connection_limit_reported_as_400_greeting_still_plays() {
    plays_through(Behaviour {
        max_connections: Some(2),
        refusal: Refusal::Greeting400,
        delay: Duration::from_millis(5),
        ..Behaviour::default()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sockets_closed_by_the_provider_are_replaced() {
    plays_through(Behaviour {
        drop_after: Some(5),
        ..Behaviour::default()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn damaged_delivery_is_asked_for_again() {
    let damaged = Arc::new(3.into());
    let mock = plays_through(Behaviour {
        corrupt: Some(Arc::clone(&damaged)),
        ..Behaviour::default()
    })
    .await;
    assert_eq!(damaged.load(Ordering::SeqCst), 0);
    assert!(mock.counters.bodies.load(Ordering::SeqCst) > 37);
}

#[tokio::test(flavor = "multi_thread")]
async fn silent_socket_is_given_up_on() {
    let data = support::payload(600_000, 8);
    let post = support::post(&[("a.mkv".into(), data.clone())], ARTICLE);
    let behaviour = Behaviour {
        stall: Some(Arc::new(2.into())),
        ..Behaviour::default()
    };
    let settings = Settings {
        stall: Duration::from_millis(300),
        ..Settings::default()
    };
    let (stream, _mock) = open(post, behaviour, settings).await;
    let (_, body) = fetch(&stream.url, None).await;
    assert!(body == data);
}

#[tokio::test(flavor = "multi_thread")]
async fn article_refused_with_423_counts_as_missing() {
    let mut post = support::post(&[("a.mkv".into(), support::payload(100_000, 2))], ARTICLE);
    post.articles.remove("file0.part0@mock.invalid");
    let behaviour = Behaviour {
        missing_reply: Some("423 no article with that number\r\n"),
        ..Behaviour::default()
    };
    let mock = support::serve(post.articles, behaviour, 0).await;
    let gone = usenet_engine::open(
        post.nzb.as_bytes(),
        vec![server(mock.port)],
        Settings::default(),
    )
    .await;
    assert!(matches!(gone.err(), Some(UsenetError::MissingArticle(_))));
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_password_and_missing_article_are_reported() {
    let post = support::post(&[("a.mkv".into(), support::payload(100_000, 2))], ARTICLE);
    let mock = support::serve(post.articles.clone(), Behaviour::default(), 0).await;
    let mut wrong = server(mock.port);
    wrong.password = "nope".into();
    let refused = usenet_engine::open(post.nzb.as_bytes(), vec![wrong], Settings::default()).await;
    assert_eq!(refused.err(), Some(UsenetError::Authentication));

    let mut articles = post.articles;
    articles.remove("file0.part0@mock.invalid");
    let mock = support::serve(articles, Behaviour::default(), 0).await;
    let gone = usenet_engine::open(
        post.nzb.as_bytes(),
        vec![server(mock.port)],
        Settings::default(),
    )
    .await;
    assert!(matches!(gone.err(), Some(UsenetError::MissingArticle(_))));
}

#[tokio::test(flavor = "multi_thread")]
async fn tls_provider_is_accepted_by_its_pinned_certificate() {
    use sha2::Digest;
    use tokio_rustls::TlsAcceptor;
    use tokio_rustls::rustls::{ServerConfig, crypto, pki_types::PrivateKeyDer};

    let identity = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let certificate = identity.cert.der().clone();
    let key = PrivateKeyDer::try_from(identity.signing_key.serialize_der()).unwrap();
    let config =
        ServerConfig::builder_with_provider(Arc::new(crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate.clone()], key)
            .unwrap();
    let data = support::payload(200_000, 4);
    let post = support::post(&[("a.mkv".into(), data.clone())], ARTICLE);
    let behaviour = Behaviour {
        tls: Some(TlsAcceptor::from(Arc::new(config))),
        ..Behaviour::default()
    };
    let mock = support::serve(post.articles, behaviour, 0).await;

    let mut untrusted = server(mock.port);
    untrusted.tls = true;
    let refused = usenet_engine::open(
        post.nzb.as_bytes(),
        vec![untrusted.clone()],
        Settings::default(),
    )
    .await;
    assert!(matches!(refused.err(), Some(UsenetError::Connection(_))));

    let fingerprint = sha2::Sha256::digest(&certificate);
    untrusted.trusted_fingerprint = Some(fingerprint.iter().map(|b| format!("{b:02x}")).collect());
    let stream = usenet_engine::open(post.nzb.as_bytes(), vec![untrusted], Settings::default())
        .await
        .unwrap();
    let (_, body) = fetch(&stream.url, None).await;
    assert!(body == data);
}

async fn refusal(name: &str, volume: Vec<u8>) -> String {
    let post = support::post(&[(name.into(), volume)], ARTICLE);
    let mock = support::serve(post.articles, Behaviour::default(), 0).await;
    let opened = usenet_engine::open(
        post.nzb.as_bytes(),
        vec![server(mock.port)],
        Settings::default(),
    )
    .await;
    match opened.err() {
        Some(UsenetError::BadArchive(why)) => why,
        other => panic!("expected a bad archive, got {other:?}"),
    }
}

async fn forged(forged: Forged) -> String {
    refusal("sample-set.rar", support::forged_volume(forged)).await
}

#[tokio::test(flavor = "multi_thread")]
async fn rar5_sizes_past_the_volume_are_refused() {
    let name = Forged::Rar5Header(support::rar5_file_header(5, 5, u64::MAX));
    assert_eq!(forged(name).await, "oversized field");
    let data = Forged::Rar5Header(support::rar5_file_header(u64::MAX, u64::MAX, 5));
    assert_eq!(forged(data).await, "data runs past the volume");

    let endless = [b"Rar!\x1a\x07\x01\x00".as_slice(), &[0; 4], &[0xff; 16]].concat();
    assert_eq!(refusal("a.rar", endless).await, "invalid header size");
    let mut number = vec![2, 2];
    number.extend([0xff; 9]);
    number.push(0x7f);
    assert_eq!(forged(Forged::Rar5Header(number)).await, "oversized number");
}

#[tokio::test(flavor = "multi_thread")]
async fn rar4_sizes_past_the_header_or_volume_are_refused() {
    let file = |packed: u32, name_len: u16| {
        let mut body = packed.to_le_bytes().to_vec();
        body.extend(5u32.to_le_bytes());
        body.extend([0; 9]);
        body.extend([29, 0x30]);
        body.extend(name_len.to_le_bytes());
        body.extend([0; 4]);
        body.extend(b"a.mkv");
        Forged::Rar4Header(0x74, 0x8000, body)
    };
    assert_eq!(forged(file(5, u16::MAX)).await, "oversized name");
    assert_eq!(forged(file(5, 100)).await, "truncated header");
    assert_eq!(forged(file(u32::MAX, 5)).await, "data runs past the volume");
}

#[tokio::test(flavor = "multi_thread")]
async fn flood_of_empty_headers_is_cut_off() {
    let one = support::forged_volume(Forged::Rar4Header(0x7a, 0, Vec::new()));
    let mut volume = one.clone();
    for _ in 0..10_001 {
        volume.extend(&one[7..]);
    }
    assert_eq!(refusal("a.rar", volume).await, "too many headers");
}

#[tokio::test(flavor = "multi_thread")]
async fn volume_number_at_the_integer_limit_is_not_a_volume() {
    let name = format!("a.r{}", usize::MAX);
    let post = support::post(&[(name, support::payload(100, 1))], ARTICLE);
    let mock = support::serve(post.articles, Behaviour::default(), 0).await;
    let opened = usenet_engine::open(
        post.nzb.as_bytes(),
        vec![server(mock.port)],
        Settings::default(),
    )
    .await;
    assert_eq!(opened.err(), Some(UsenetError::NoVideo));
}

#[tokio::test(flavor = "multi_thread")]
async fn endless_replies_are_cut_off() {
    for flood in [Flood::Line, Flood::Body] {
        let post = support::post(&[("a.mkv".into(), support::payload(1000, 3))], ARTICLE);
        let behaviour = Behaviour {
            flood: Some(flood),
            ..Behaviour::default()
        };
        let mock = support::serve(post.articles, behaviour, 0).await;
        let opened = usenet_engine::open(
            post.nzb.as_bytes(),
            vec![server(mock.port)],
            Settings::default(),
        )
        .await;
        let Some(UsenetError::Connection(why)) = opened.err() else {
            panic!("the reply was accepted");
        };
        assert!(why.contains("byte bound"), "{why}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_articles_are_fetched_from_the_next_provider() {
    let data = support::payload(200_000, 21);
    let post = support::post(&[("a.mkv".into(), data.clone())], ARTICLE);
    let mut holed = post.articles.clone();
    holed
        .retain(|id, _| !id.ends_with("part3@mock.invalid") && !id.ends_with("part7@mock.invalid"));
    let first = support::serve(holed, Behaviour::default(), 0).await;
    let second = support::serve(post.articles, Behaviour::default(), 0).await;
    let providers = vec![server(first.port), server(second.port)];
    let stream = usenet_engine::open(post.nzb.as_bytes(), providers, Settings::default())
        .await
        .unwrap();
    let (_, body) = fetch(&stream.url, None).await;
    assert!(body == data);
    assert_eq!(second.counters.bodies.load(Ordering::SeqCst), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_provider_that_rejects_the_login_or_is_unreachable_is_skipped() {
    let data = support::payload(100_000, 22);
    let post = support::post(&[("a.mkv".into(), data.clone())], ARTICLE);
    let mock = support::serve(post.articles, Behaviour::default(), 0).await;
    let mut rejected = server(mock.port);
    rejected.password = "wrong".into();
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let unreachable = server(closed.local_addr().unwrap().port());
    drop(closed);
    let providers = vec![rejected.clone(), unreachable, server(mock.port)];
    let stream = usenet_engine::open(post.nzb.as_bytes(), providers, Settings::default())
        .await
        .unwrap();
    let (_, body) = fetch(&stream.url, None).await;
    assert!(body == data);
    assert_eq!(
        usenet_engine::probe(&rejected).await,
        Err(UsenetError::Authentication)
    );
    assert_eq!(usenet_engine::probe(&server(mock.port)).await, Ok(()));
}
