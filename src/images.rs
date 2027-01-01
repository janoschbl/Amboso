//! Lets GPUI load pictures through the signed-in client.

use std::sync::{Arc, Mutex, PoisonError};

use amboso_core::api::{self, Client, Reply};
use gpui_kit::http_client::{self, AsyncBody, HttpClient};
use ureq::http;

use crate::markdown;

/// Loads avatars, pictures and previews of videos in comments for GPUI. The token goes to our server only.
pub struct ImageHttp(pub Mutex<Option<Arc<Client>>>);

impl HttpClient for ImageHttp {
    fn user_agent(&self) -> Option<&http_client::http::HeaderValue> {
        None
    }

    fn proxy(&self) -> Option<&http_client::Url> {
        None
    }

    fn send(
        &self,
        request: http_client::http::Request<AsyncBody>,
    ) -> futures::future::BoxFuture<'static, anyhow::Result<http_client::Response<AsyncBody>>> {
        let client = self.0.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let url = request.uri().to_string();
        let (sender, receiver) = futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let reply = match client {
                Some(client) => match markdown::poster_source(&url).map(str::to_owned) {
                    Some(video) => {
                        let fetch = Arc::new(move |start, length| client.fetch_part(&video, start, length));
                        let body = crate::video::poster(fetch);
                        Ok(Reply { status: 200, headers: http::HeaderMap::new(), body })
                    }
                    None => client.fetch(&url, &[]),
                },
                None => api::send("GET", &url, &[], None),
            };
            let _ = sender.send(reply);
        });
        Box::pin(async move {
            let reply = receiver.await??;
            let mut response = http_client::Response::builder().status(reply.status);
            if let Some(kind) = reply.headers.get("content-type") {
                response = response.header("content-type", kind.as_bytes());
            }
            Ok(response.body(AsyncBody::from(reply.body))?)
        })
    }
}
