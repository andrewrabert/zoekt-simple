//! The mock code host: scripted API replies, git's dumb HTTP protocol served
//! from the fixture repository, and a log of every request.

use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};

use crate::scenario::Route;

/// Files git fetches over dumb HTTP, after the repository's path.
static GIT_FILE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"^(.*?)/(info/refs|HEAD|objects/.+)$").expect("valid regex")
});

/// Request headers that are the transport's, not the client's.
const TRANSPORT_HEADERS: [&str; 3] = ["host", "content-length", "connection"];

pub struct MockHost {
    port: u16,
    session: Arc<Mutex<Session>>,
}

struct Session {
    routes: BTreeMap<String, Route>,
    log: Vec<String>,
    base: String,
    fixture: PathBuf,
}

struct Request {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

enum Incoming {
    Request(Request),
    Closed,
}

struct Response {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl MockHost {
    /// Listens on a free local port for the rest of the run.
    pub fn start(fixture: PathBuf) -> io::Result<MockHost> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let session = Arc::new(Mutex::new(Session {
            routes: BTreeMap::new(),
            log: Vec::new(),
            base: format!("http://127.0.0.1:{port}"),
            fixture,
        }));
        let shared = Arc::clone(&session);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let session = Arc::clone(&shared);
                std::thread::spawn(move || serve_connection(stream, &session));
            }
        });
        Ok(MockHost { port, session })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Serves these routes, with an empty log, until `finish`.
    pub fn begin(&self, routes: BTreeMap<String, Route>) {
        let mut session = lock(&self.session);
        session.routes = routes;
        session.log.clear();
    }

    /// The requests logged since `begin`.
    pub fn finish(&self) -> Vec<String> {
        let mut session = lock(&self.session);
        session.routes.clear();
        std::mem::take(&mut session.log)
    }
}

fn lock(session: &Mutex<Session>) -> MutexGuard<'_, Session> {
    session.lock().unwrap_or_else(PoisonError::into_inner)
}

fn serve_connection(stream: TcpStream, session: &Mutex<Session>) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    while let Ok(Incoming::Request(request)) = read_request(&mut reader) {
        let response = respond(&request, session);
        if write_response(&mut writer, &request, &response).is_err() {
            return;
        }
    }
}

fn read_request(reader: &mut BufReader<TcpStream>) -> io::Result<Incoming> {
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(Incoming::Closed);
    }
    let mut parts = line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return Ok(Incoming::Closed);
    };
    let (method, target) = (method.to_owned(), target.to_owned());
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 {
            return Ok(Incoming::Closed);
        }
        let header = header.trim_end_matches(['\r', '\n']);
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
    }
    let length = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Incoming::Request(Request {
        method,
        target,
        headers,
        body,
    }))
}

fn respond(request: &Request, session: &Mutex<Session>) -> Response {
    let (path, query) = request
        .target
        .split_once('?')
        .unwrap_or((request.target.as_str(), ""));
    let mut session = lock(session);
    let is_api = path.starts_with("/api/") || path.starts_with("/rest/");
    if let Some(git) = GIT_FILE.captures(path).filter(|_| !is_api) {
        let authorization = request.header("authorization");
        let entry = format!(
            "git {} {}/{} | authorization: {authorization}",
            request.method, &git[1], &git[2]
        );
        session.log.push(entry);
        return match std::fs::read(session.fixture.join(&git[2])) {
            Ok(body) => Response {
                status: 200,
                headers: vec![("Content-Type".to_owned(), "text/plain".to_owned())],
                body,
            },
            Err(_) => Response::text(404, "not found"),
        };
    }
    let entry = request.render();
    let base = session.base.clone();
    let hostport = base.trim_start_matches("http://").to_owned();
    let fill = |text: &str| {
        text.replace("{BASE}", &base)
            .replace("{HOSTPORT}", &hostport)
    };
    let route = match route_key(
        &session.routes,
        &request.method,
        &request.target,
        path,
        query,
    ) {
        RouteKey::Found(key) => session.routes.get_mut(&key),
        RouteKey::Missing => None,
    };
    let Some(route) = route else {
        session.log.push(format!("UNROUTED {entry}"));
        return Response::text(404, "no route");
    };
    let reply = route.next_reply();
    let mut headers: Vec<(String, String)> = reply
        .headers
        .iter()
        .map(|(name, value)| (name.clone(), fill(value)))
        .collect();
    if headers.is_empty() {
        headers.push(("Content-Type".to_owned(), "application/json".to_owned()));
    }
    let response = Response {
        status: reply.status,
        headers,
        body: fill(&reply.body.text()).into_bytes(),
    };
    session.log.push(entry);
    response
}

enum RouteKey {
    Found(String),
    Missing,
}

/// The route for a request: `METHOD target` exactly, else `METHOD path?*`
/// for any query, else `METHOD path@param=value` for one query parameter's
/// value (empty when absent).
fn route_key(
    routes: &BTreeMap<String, Route>,
    method: &str,
    target: &str,
    path: &str,
    query: &str,
) -> RouteKey {
    let exact = format!("{method} {target}");
    if routes.contains_key(&exact) {
        return RouteKey::Found(exact);
    }
    let any_query = format!("{method} {path}?*");
    if routes.contains_key(&any_query) {
        return RouteKey::Found(any_query);
    }
    let prefix = format!("{method} {path}@");
    let by_param = routes.keys().find_map(|key| {
        let (param, value) = key.strip_prefix(&prefix)?.split_once('=')?;
        let actual = form_urlencoded::parse(query.as_bytes())
            .find(|(name, _)| name == param)
            .map(|(_, value)| value.into_owned())
            .unwrap_or_default();
        (actual == value).then(|| key.clone())
    });
    match by_param {
        Some(key) => RouteKey::Found(key),
        None => RouteKey::Missing,
    }
}

impl Request {
    fn header(&self, name: &str) -> &str {
        self.headers
            .iter()
            .find(|(header, _)| header == name)
            .map_or("", |(_, value)| value.as_str())
    }

    /// One log line: method, target, the client's headers in name order and
    /// the body. reqwest always sends `Accept: */*` when no Accept header is
    /// set, which means the same as sending none, so it is left out.
    fn render(&self) -> String {
        let mut headers: Vec<String> = self
            .headers
            .iter()
            .filter(|(name, value)| {
                !TRANSPORT_HEADERS.contains(&name.as_str()) && !(name == "accept" && value == "*/*")
            })
            .map(|(name, value)| format!("{name}: {value}"))
            .collect();
        headers.sort();
        format!(
            "{} {} | {} | body: {}",
            self.method,
            self.target,
            headers.join("; "),
            String::from_utf8_lossy(&self.body)
        )
    }
}

impl Response {
    fn text(status: u16, text: &str) -> Response {
        Response {
            status,
            headers: vec![("Content-Type".to_owned(), "text/plain".to_owned())],
            body: text.as_bytes().to_vec(),
        }
    }
}

fn write_response(
    writer: &mut TcpStream,
    request: &Request,
    response: &Response,
) -> io::Result<()> {
    let reason = match response.status {
        200 => "OK",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Status",
    };
    let mut head = format!("HTTP/1.1 {} {reason}\r\n", response.status);
    for (name, value) in &response.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!("Content-Length: {}\r\n\r\n", response.body.len()));
    writer.write_all(head.as_bytes())?;
    if request.method != "HEAD" {
        writer.write_all(&response.body)?;
    }
    writer.flush()
}
