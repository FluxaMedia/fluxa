use std::sync::mpsc::{Receiver, channel};

#[cfg(not(target_arch = "wasm32"))]
pub fn fetch_text(url: &str) -> Receiver<Option<String>> {
    use crate::executor::BundledRoots;
    use std::time::Duration;

    let (sender, receiver) = channel();
    let url = url.to_owned();
    std::thread::spawn(move || {
        let text = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()
            .and_then(|runtime| {
                runtime.block_on(async {
                    let client = reqwest::Client::builder()
                        .bundled_roots()
                        .timeout(Duration::from_secs(15))
                        .build()
                        .ok()?;
                    client.get(&url).send().await.ok()?.text().await.ok()
                })
            });
        let _ = sender.send(text);
    });
    receiver
}

#[cfg(target_arch = "wasm32")]
pub fn fetch_text(url: &str) -> Receiver<Option<String>> {
    let (sender, receiver) = channel();
    let url = url.to_owned();
    wasm_bindgen_futures::spawn_local(async move {
        let text = match reqwest::get(url).await {
            Ok(response) if response.status().is_success() => response.text().await.ok(),
            _ => None,
        };
        let _ = sender.send(text);
    });
    receiver
}
