//! One mail route per process. A restart changes the route for all accounts together,
//! including long-lived IMAP sessions and pooled HTTP connections.

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::OnceLock;

use reqwest::{ClientBuilder, Proxy};
use tokio::net::TcpStream;
use tokio_socks::tcp::Socks5Stream;

static ROUTE: OnceLock<Route> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Direct,
    Socks(SocketAddr),
    Invalid,
}

impl Route {
    fn parse(value: &str) -> Self {
        if value.is_empty() {
            return Self::Direct;
        }
        match value.parse::<SocketAddr>() {
            Ok(addr) if addr.port() != 0 && !addr.ip().is_unspecified() => Self::Socks(addr),
            _ => Self::Invalid,
        }
    }

    async fn connect(self, host: &str, port: u16) -> io::Result<TcpStream> {
        match self {
            Self::Invalid => Err(io::Error::new(io::ErrorKind::InvalidInput, INVALID)),
            // A local mail bridge must stay on this computer.
            Self::Direct => TcpStream::connect((host, port)).await,
            Self::Socks(_) if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()) => {
                TcpStream::connect((host, port)).await
            }
            Self::Socks(proxy) => Socks5Stream::connect(proxy, (host, port))
                .await
                .map(Socks5Stream::into_inner)
                .map_err(|_| io::Error::other("SOCKS5 proxy connection failed")),
        }
    }

    fn http(self, client: ClientBuilder) -> Result<ClientBuilder, &'static str> {
        match self {
            Self::Direct => Ok(client),
            Self::Invalid => Err(INVALID),
            Self::Socks(addr) => {
                // The h in socks5h sends the destination name to the proxy, as for IMAP.
                let proxy = Proxy::all(format!("socks5h://{addr}")).map_err(|_| INVALID)?;
                Ok(client.proxy(proxy))
            }
        }
    }
}

const INVALID: &str = "Invalid SOCKS5 proxy address in Advanced settings";

/// Call before opening the first account. An unreadable or malformed setting blocks
/// mail connections until the user corrects it. Never log a user-supplied value.
pub fn configure(value: &str) {
    ROUTE.get_or_init(|| Route::parse(value));
}

/// Is this a numeric SOCKS5 endpoint with a nonzero port?
pub fn valid_endpoint(value: &str) -> bool {
    matches!(Route::parse(value), Route::Socks(_))
}

fn route() -> Route {
    ROUTE.get().copied().unwrap_or(Route::Direct)
}

/// Skip local DNS discovery records when the proxy handles name resolution.
pub fn enabled() -> bool {
    route() != Route::Direct
}

/// The caller applies its connect timeout to the whole handshake.
pub async fn connect(host: &str, port: u16) -> io::Result<TcpStream> {
    route().connect(host, port).await
}

/// Apply the same route to account APIs, sign-in and discovery.
pub fn http(client: ClientBuilder) -> Result<ClientBuilder, &'static str> {
    route().http(client)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::time::{Duration, timeout};

    #[test]
    fn only_an_empty_setting_is_direct() {
        assert_eq!(Route::parse(""), Route::Direct);
        for address in ["127.0.0.1:10808", "[::1]:1080", "192.0.2.1:8080"] {
            assert!(valid_endpoint(address));
        }
        for address in [
            "invalid",
            "0.0.0.0:1080",
            "127.0.0.1:0",
            "127.0.0.1:65536",
            "user:password@127.0.0.1:1080",
            "localhost:1080",
        ] {
            assert_eq!(Route::parse(address), Route::Invalid);
            assert!(
                Route::parse(address)
                    .http(reqwest::Client::builder())
                    .is_err()
            );
        }
    }

    async fn listener() -> TcpListener {
        TcpListener::bind("127.0.0.1:0").await.unwrap()
    }

    async fn handshake(proxy: &TcpListener, host: &str, port: u16) -> TcpStream {
        let (mut socket, _) = proxy.accept().await.unwrap();
        let mut greeting = [0; 3];
        socket.read_exact(&mut greeting).await.unwrap();
        assert_eq!(greeting, [5, 1, 0]);
        socket.write_all(&[5, 0]).await.unwrap();
        let mut request = [0; 5];
        socket.read_exact(&mut request).await.unwrap();
        assert_eq!(request, [5, 1, 0, 3, host.len() as u8]);
        let mut name = vec![0; host.len()];
        socket.read_exact(&mut name).await.unwrap();
        assert_eq!(name, host.as_bytes());
        assert_eq!(socket.read_u16().await.unwrap(), port);
        socket
    }

    #[tokio::test]
    async fn remote_dns_and_an_immediate_server_greeting() {
        for (host, port, greeting) in [
            ("imap.example.invalid", 993, "* OK ready\r\n"),
            ("smtp.example.invalid", 587, "220 ready\r\n"),
        ] {
            let proxy = listener().await;
            let route = Route::Socks(proxy.local_addr().unwrap());
            let server = async {
                let mut socket = handshake(&proxy, host, port).await;
                // STARTTLS servers can greet the client in the same packet as SOCKS success.
                let mut reply = vec![5, 0, 0, 1, 127, 0, 0, 1, 0, 0];
                reply.extend_from_slice(greeting.as_bytes());
                socket.write_all(&reply).await.unwrap();
                assert_eq!(socket.read_u8().await.unwrap(), 42);
            };
            let client = async {
                let mut socket = route.connect(host, port).await.unwrap();
                let mut received = vec![0; greeting.len()];
                socket.read_exact(&mut received).await.unwrap();
                assert_eq!(received, greeting.as_bytes());
                socket.write_u8(42).await.unwrap();
            };
            timeout(Duration::from_secs(5), async {
                tokio::join!(server, client)
            })
            .await
            .unwrap();
        }
    }

    #[tokio::test]
    async fn provider_https_sends_the_name_to_socks_before_tls() {
        let proxy = listener().await;
        let route = Route::Socks(proxy.local_addr().unwrap());
        let client = route
            .http(reqwest::Client::builder())
            .unwrap()
            .build()
            .unwrap();
        let server = async {
            let mut socket = handshake(&proxy, "api.example.invalid", 443).await;
            socket
                .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
                .await
                .unwrap();
            assert_eq!(socket.read_u8().await.unwrap(), 0x16); // TLS handshake
        };
        let request = client.get("https://api.example.invalid/").send();
        let (_, result) = timeout(Duration::from_secs(5), async {
            tokio::join!(server, request)
        })
        .await
        .unwrap();
        assert!(result.is_err()); // the fake closed before TLS completed
    }

    #[tokio::test]
    async fn refusal_does_not_retry_direct_and_a_local_bridge_stays_local() {
        let proxy = listener().await;
        let route = Route::Socks(proxy.local_addr().unwrap());
        let local = listener().await;
        let port = local.local_addr().unwrap().port();
        let server = async {
            let mut socket = handshake(&proxy, "localhost", port).await;
            socket
                .write_all(&[5, 5, 0, 1, 127, 0, 0, 1, 0, 0])
                .await
                .unwrap();
        };
        let (_, result) = timeout(Duration::from_secs(5), async {
            tokio::join!(server, route.connect("localhost", port))
        })
        .await
        .unwrap();
        assert!(result.is_err());
        assert!(route.connect("127.0.0.1", port).await.is_ok());
        assert!(Route::Direct.connect("127.0.0.1", port).await.is_ok());
        assert!(Route::Invalid.connect("127.0.0.1", port).await.is_err());
    }
}
