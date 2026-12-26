use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use super::UsenetError;
use super::content::{Content, Reader};
use super::fetch::Fetcher;

#[derive(Clone)]
struct Served {
    token: Arc<str>,
    content: Arc<Content>,
    fetcher: Arc<Fetcher>,
}

pub fn serve(
    listener: TcpListener,
    content: Arc<Content>,
    fetcher: Arc<Fetcher>,
    shutdown: CancellationToken,
) -> Result<String, UsenetError> {
    let address = listener
        .local_addr()
        .map_err(|e| UsenetError::Connection(e.to_string()))?;
    let token: String = (0..2)
        .map(|_| format!("{:016x}", RandomState::new().build_hasher().finish()))
        .collect();
    let name: String = url::form_urlencoded::byte_serialize(content.name.as_bytes()).collect();
    let url = format!("http://{address}/{token}/{}", name.replace('+', "%20"));
    let app = Router::new()
        .route("/{token}/{name}", get(stream))
        .with_state(Served {
            token: token.into(),
            content,
            fetcher,
        });
    tokio::spawn(async move {
        let serving = async { axum::serve(listener, app).await };
        shutdown.run_until_cancelled(serving).await;
    });
    Ok(url)
}

fn range(value: &str, size: u64) -> Option<Option<(u64, u64)>> {
    let Some((first, last)) = value
        .strip_prefix("bytes=")
        .filter(|spec| !spec.contains(','))
        .and_then(|spec| spec.split_once('-'))
    else {
        return Some(None);
    };
    let (start, end) = match (first.trim().parse::<u64>(), last.trim().parse::<u64>()) {
        (Ok(start), Ok(end)) if start <= end => (start, end.min(size - 1)),
        (Ok(start), Err(_)) if last.trim().is_empty() => (start, size - 1),
        (Err(_), Ok(suffix)) if first.trim().is_empty() && suffix > 0 => {
            (size.saturating_sub(suffix), size - 1)
        }
        (Err(_), Ok(0)) => return None,
        _ => return Some(None),
    };
    (start < size).then_some(Some((start, end)))
}

async fn stream(
    State(served): State<Served>,
    Path((token, _)): Path<(String, String)>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    if *served.token != *token {
        return StatusCode::NOT_FOUND.into_response();
    }
    let size = served.content.size;
    let requested = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let Some(partial) = requested.map_or(Some(None), |value| range(value, size)) else {
        return (
            StatusCode::RANGE_NOT_SATISFIABLE,
            [(header::CONTENT_RANGE, format!("bytes */{size}"))],
        )
            .into_response();
    };
    let (start, end) = partial.unwrap_or((0, size - 1));
    let length = end - start + 1;
    let mut response = Response::builder()
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, length);
    if partial.is_some() {
        response = response
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}"));
    }
    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        let mut reader = Reader::new(served.content.clone(), served.fetcher.clone(), start);
        let first = match reader.chunk(length).await {
            Ok(chunk) => chunk,
            Err(error) => {
                served.fetcher.record(error.clone());
                return (StatusCode::BAD_GATEWAY, error.to_string()).into_response();
            }
        };
        let left = length - first.len() as u64;
        let rest = futures_util::stream::try_unfold(
            (reader, left, served.fetcher.clone()),
            |(mut reader, left, fetcher)| async move {
                if left == 0 {
                    return Ok::<_, UsenetError>(None);
                }
                let chunk = reader
                    .chunk(left)
                    .await
                    .inspect_err(|error| fetcher.record(error.clone()))?;
                let left = left - chunk.len() as u64;
                Ok(Some((chunk, (reader, left, fetcher))))
            },
        );
        let head = futures_util::stream::iter([Ok(first)]);
        Body::from_stream(futures_util::StreamExt::chain(head, rest))
    };
    response
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[cfg(test)]
mod tests {
    use super::range;

    #[test]
    fn range_forms_mpv_and_ffmpeg_send() {
        assert_eq!(range("bytes=0-", 100), Some(Some((0, 99))));
        assert_eq!(range("bytes=10-19", 100), Some(Some((10, 19))));
        assert_eq!(range("bytes=-10", 100), Some(Some((90, 99))));
        assert_eq!(range("bytes=90-500", 100), Some(Some((90, 99))));
        assert_eq!(range("bytes=100-", 100), None);
        assert_eq!(range("bytes=0-1,4-5", 100), Some(None));
    }
}
