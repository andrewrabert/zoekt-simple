use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::header::CONTENT_TYPE;

use crate::file_content::FileContent;
use crate::mirror::bitbucket_server::TlsVerification;

/// The base URL of a zoekt-simple server, as given by --zoekt-url or
/// ZOEKT_URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServerUrl(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("zoekt URL is required (set -zoekt-url or ZOEKT_URL)")]
pub struct MissingServerUrl;

/// The HTTP client of the search and get-file commands.
#[derive(Debug, Clone)]
pub(crate) struct ServerClient {
    base: ServerUrl,
    http: reqwest::Client,
}

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error(transparent)]
    Transport(reqwest::Error),
    #[error("server returned HTTP {status}: {body}")]
    Status { status: u16, body: String },
    #[error(transparent)]
    Decode(serde_json::Error),
    #[error(transparent)]
    Reply(#[from] zoekt_http::ReplyError),
}

/// Go url.QueryEscape keeps letters, digits and "-_.~"; a space becomes
/// "+" afterwards.
const QUERY_ESCAPE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

impl ServerClient {
    pub(crate) fn new(base: ServerUrl, tls: TlsVerification) -> ServerClient {
        let http = reqwest::Client::builder()
            .tls_danger_accept_invalid_certs(tls == TlsVerification::Skip)
            .build()
            .unwrap_or_default();
        ServerClient { base, http }
    }

    /// POST /api/search with Go's {"Q", "Opts": {MaxDocDisplayCount,
    /// NumContextLines}} body.
    pub(crate) async fn search(
        &self,
        query: &str,
        max_results: i64,
        context_lines: i64,
    ) -> Result<zoekt_index::SearchResult, ClientError> {
        let body = serde_json::json!({
            "Q": query,
            "Opts": {
                "MaxDocDisplayCount": max_results,
                "NumContextLines": context_lines,
            },
        });
        let reply: zoekt_http::SearchReply<'static> = self.post_json("/api/search", &body).await?;
        Ok(zoekt_index::SearchResult::try_from(reply.result)?)
    }

    /// POST /api/list with a {"Q"} body; the names of the listed
    /// repositories, in reply order.
    pub(crate) async fn list(
        &self,
        query: &str,
    ) -> Result<Vec<zoekt_index::RepoName>, ClientError> {
        let body = serde_json::json!({ "Q": query });
        let reply: zoekt_http::ListReply = self.post_json("/api/list", &body).await?;
        Ok(reply
            .list
            .repos
            .unwrap_or_default()
            .into_iter()
            .map(|entry| {
                zoekt_index::RepoName::try_from(entry.repository.name)
                    .map_err(zoekt_http::ReplyError::from)
            })
            .collect::<Result<_, _>>()?)
    }

    /// GET /api/file?repo=&path=; the raw file bytes.
    pub(crate) async fn get_file(
        &self,
        repo: &str,
        path: &str,
    ) -> Result<FileContent, ClientError> {
        let escape = |value: &str| {
            utf8_percent_encode(value, QUERY_ESCAPE)
                .to_string()
                .replace("%20", "+")
        };
        let url = format!(
            "{}/api/file?repo={}&path={}",
            self.base.trimmed(),
            escape(repo),
            escape(path)
        );
        let response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(ClientError::Transport)?;
        let status = response.status();
        let body = response.bytes().await.map_err(ClientError::Transport)?;
        if status != reqwest::StatusCode::OK {
            return Err(ClientError::Status {
                status: status.as_u16(),
                body: String::from_utf8_lossy(&body).into_owned(),
            });
        }
        Ok(FileContent::from(body.to_vec()))
    }

    /// Posts a JSON body and decodes the first JSON value of a 200 reply,
    /// as Go's json.NewDecoder(resp.Body).Decode does.
    async fn post_json<T: serde::de::DeserializeOwned>(
        &self,
        endpoint: &str,
        body: &serde_json::Value,
    ) -> Result<T, ClientError> {
        let url = format!("{}{endpoint}", self.base.trimmed());
        let encoded = serde_json::to_vec(body).map_err(ClientError::Decode)?;
        let response = self
            .http
            .post(url)
            .header(CONTENT_TYPE, "application/json")
            .body(encoded)
            .send()
            .await
            .map_err(ClientError::Transport)?;
        let status = response.status();
        let bytes = response.bytes().await.map_err(ClientError::Transport)?;
        if status != reqwest::StatusCode::OK {
            return Err(ClientError::Status {
                status: status.as_u16(),
                body: String::from_utf8_lossy(&bytes).into_owned(),
            });
        }
        match serde_json::Deserializer::from_slice(&bytes)
            .into_iter::<T>()
            .next()
        {
            Some(decoded) => decoded.map_err(ClientError::Decode),
            None => Err(ClientError::Decode(
                <serde_json::Error as serde::de::Error>::custom("EOF"),
            )),
        }
    }
}

impl ServerUrl {
    /// Go `strings.TrimRight(baseURL, "/")`.
    fn trimmed(&self) -> &str {
        self.0.trim_end_matches('/')
    }
}

/// An empty URL counts as missing, as Go checks `url == ""`.
impl std::str::FromStr for ServerUrl {
    type Err = MissingServerUrl;

    fn from_str(url: &str) -> Result<ServerUrl, MissingServerUrl> {
        if url.is_empty() {
            return Err(MissingServerUrl);
        }
        Ok(ServerUrl(url.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_server_url_is_missing() {
        assert_eq!("".parse::<ServerUrl>(), Err(MissingServerUrl));
        assert_eq!(
            MissingServerUrl.to_string(),
            "zoekt URL is required (set -zoekt-url or ZOEKT_URL)"
        );
    }

    #[test]
    fn server_url_keeps_the_text_as_given() {
        assert_eq!(
            "http://zoekt:8000/".parse::<ServerUrl>(),
            Ok(ServerUrl("http://zoekt:8000/".to_owned()))
        );
    }

    #[test]
    fn endpoint_base_drops_every_trailing_slash() {
        let url: ServerUrl = "http://zoekt:8000///".parse().unwrap();
        assert_eq!(url.trimmed(), "http://zoekt:8000");
        let url: ServerUrl = "http://zoekt/index/work".parse().unwrap();
        assert_eq!(url.trimmed(), "http://zoekt/index/work");
        let url: ServerUrl = "/".parse().unwrap();
        assert_eq!(url.trimmed(), "");
    }

    #[test]
    fn query_escape_keeps_only_unreserved_characters() {
        let escaped = utf8_percent_encode("aZ09-_.~ /&=+?#%é", QUERY_ESCAPE).to_string();
        assert_eq!(escaped, "aZ09-_.~%20%2F%26%3D%2B%3F%23%25%C3%A9");
    }

    #[test]
    fn status_errors_show_the_code_and_body() {
        let err = ClientError::Status {
            status: 404,
            body: "file not found\n".to_owned(),
        };
        assert_eq!(
            err.to_string(),
            "server returned HTTP 404: file not found\n"
        );
    }

    #[test]
    fn building_a_client_does_not_contact_the_server() {
        let url: ServerUrl = "http://127.0.0.1:9".parse().unwrap();
        let client = ServerClient::new(url.clone(), TlsVerification::Skip);
        assert_eq!(client.base, url);
    }
}
