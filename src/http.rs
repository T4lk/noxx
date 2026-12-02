//! The HTTP client GPUI loads `img("https://…")` with. GPUI ships a null client, so without
//! this every cover, avatar and banner stays a placeholder. Requests run on a small tokio
//! runtime of their own (reqwest needs one) and come back as plain bytes.

use futures::FutureExt;
use futures::future::BoxFuture;
use http_client::http::HeaderValue;
use http_client::{AsyncBody, HttpClient, Request, Response, Url};
use std::sync::{Arc, LazyLock};

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

static RT: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("noxx-images")
        .enable_all()
        .build()
        .expect("image runtime")
});

pub struct ImageClient {
    client: reqwest::Client,
    ua: HeaderValue,
}

impl ImageClient {
    pub fn new() -> Arc<Self> {
        let client = reqwest::Client::builder()
            .user_agent(UA)
            .connect_timeout(std::time::Duration::from_secs(10))
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .expect("http client");
        Arc::new(ImageClient { client, ua: HeaderValue::from_static(UA) })
    }
}

/// The body of a GET, for pixels the UI bakes itself (the album glow). `None` on any
/// failure or a non-2xx status.
pub async fn get_bytes(url: String) -> Option<Vec<u8>> {
    static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
        reqwest::Client::builder()
            .user_agent(UA)
            .connect_timeout(std::time::Duration::from_secs(10))
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .expect("http client")
    });
    let task = RT.spawn(async move {
        let resp = CLIENT.get(&url).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        resp.bytes().await.ok().map(|b| b.to_vec())
    });
    task.await.ok().flatten()
}

impl HttpClient for ImageClient {
    fn user_agent(&self) -> Option<&HeaderValue> {
        Some(&self.ua)
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(&self, req: Request<AsyncBody>) -> BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
        let client = self.client.clone();
        let uri = req.uri().to_string();
        let method = req.method().clone();
        let task = RT.spawn(async move {
            let method = reqwest::Method::from_bytes(method.as_str().as_bytes())?;
            let resp = client.request(method, &uri).send().await?;
            let status = resp.status().as_u16();
            let mut out = Response::builder().status(status);
            for (k, v) in resp.headers() {
                out = out.header(k.as_str(), v.as_bytes());
            }
            let body = resp.bytes().await?.to_vec();
            anyhow::Ok(out.body(AsyncBody::from(body))?)
        });
        async move { task.await? }.boxed()
    }
}
