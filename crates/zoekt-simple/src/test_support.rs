//! Test-only stand-ins shared by the unit tests of several modules.

use std::sync::{Arc, Mutex};

/// An in-process code host on a loopback port: canned replies keyed by
/// "path?query", 404 otherwise, and every request recorded.
pub(crate) struct FakeHost {
    pub(crate) base: String,
    requests: Arc<Mutex<Vec<(String, axum::http::HeaderMap)>>>,
    server: tokio::task::JoinHandle<()>,
}

#[derive(Clone)]
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) headers: Vec<(&'static str, String)>,
    pub(crate) body: String,
}

impl Reply {
    pub(crate) fn ok(body: &str) -> Reply {
        Reply {
            status: 200,
            headers: Vec::new(),
            body: body.to_owned(),
        }
    }
}

impl FakeHost {
    pub(crate) async fn start(routes: Vec<(&str, Reply)>) -> FakeHost {
        let routes: Arc<std::collections::HashMap<String, Reply>> = Arc::new(
            routes
                .into_iter()
                .map(|(target, reply)| (target.to_owned(), reply))
                .collect(),
        );
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&requests);
        let app = axum::Router::new().fallback(move |request: axum::extract::Request| {
            let routes = Arc::clone(&routes);
            let recorded = Arc::clone(&recorded);
            async move {
                let target = request
                    .uri()
                    .path_and_query()
                    .map_or_else(String::new, |target| target.as_str().to_owned());
                recorded
                    .lock()
                    .expect("lock")
                    .push((target.clone(), request.headers().clone()));
                let reply = routes.get(&target).cloned().unwrap_or(Reply {
                    status: 404,
                    headers: Vec::new(),
                    body: String::new(),
                });
                let mut response =
                    axum::response::Response::new(axum::body::Body::from(reply.body));
                *response.status_mut() =
                    axum::http::StatusCode::from_u16(reply.status).expect("status");
                for (name, value) in reply.headers {
                    response
                        .headers_mut()
                        .append(name, value.parse().expect("header value"));
                }
                response
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let base = format!("http://{}", listener.local_addr().expect("address"));
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });
        FakeHost {
            base,
            requests,
            server,
        }
    }

    /// The "path?query" of every request so far, in order.
    pub(crate) fn targets(&self) -> Vec<String> {
        self.requests
            .lock()
            .expect("lock")
            .iter()
            .map(|(target, _)| target.clone())
            .collect()
    }

    /// The value of `name` on the `index`th request.
    pub(crate) fn header(&self, index: usize, name: &str) -> String {
        self.requests.lock().expect("lock")[index]
            .1
            .get(name)
            .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
            .unwrap_or_default()
    }
}

impl Drop for FakeHost {
    fn drop(&mut self) {
        self.server.abort();
    }
}
