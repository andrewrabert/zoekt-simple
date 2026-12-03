use std::net::{Ipv4Addr, Ipv6Addr};

/// A Go-style listen address: ":8000" listens on every interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListenAddr(String);

impl ListenAddr {
    /// The configured address, or ":8000" when none is configured.
    pub(crate) fn configured(configured: &str) -> ListenAddr {
        if configured.is_empty() {
            ListenAddr(":8000".to_owned())
        } else {
            ListenAddr(configured.to_owned())
        }
    }

    /// Binds like Go's net.Listen("tcp", addr): an empty host listens on all
    /// IPv4 and IPv6 addresses through one dual-stack socket.
    pub(crate) async fn bind(&self) -> std::io::Result<tokio::net::TcpListener> {
        match self.0.rsplit_once(':') {
            Some(("", port)) => {
                let port: u16 = port
                    .parse()
                    .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidInput, err))?;
                match tokio::net::TcpListener::bind((Ipv6Addr::UNSPECIFIED, port)).await {
                    Ok(listener) => Ok(listener),
                    Err(_) => tokio::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await,
                }
            }
            _ => tokio::net::TcpListener::bind(self.0.as_str()).await,
        }
    }
}

impl std::fmt::Display for ListenAddr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::str::FromStr for ListenAddr {
    type Err = std::convert::Infallible;

    fn from_str(addr: &str) -> Result<ListenAddr, std::convert::Infallible> {
        Ok(ListenAddr(addr.to_owned()))
    }
}
