//! Opens portal connections directly on the selected IPv4 interface.

use crate::net::Binding;
use cookie_store::CookieStore;
use http_body_util::{BodyExt, Empty};
use hyper::body::{Body, Bytes};
use hyper::{Request, Uri, header};
use hyper_util::client::legacy::Client as HttpClient;
use hyper_util::rt::{TokioExecutor, TokioIo};
use std::future::Future;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::net::{TcpSocket, TcpStream};
use tower_service::Service;
use url::Url;

#[cfg(target_os = "linux")]
use hyper_rustls::HttpsConnector;
#[cfg(any(windows, target_os = "macos"))]
use hyper_tls::HttpsConnector;

pub(super) const LIMIT: usize = 512 * 1024;

#[derive(Clone)]
struct Connector {
    binding: Binding,
    target: Ipv4Addr,
}

impl Service<Uri> for Connector {
    type Response = TokioIo<TcpStream>;
    type Error = io::Error;
    type Future = Pin<Box<dyn Future<Output = io::Result<Self::Response>> + Send>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, uri: Uri) -> Self::Future {
        // Keep the original hostname for Host and TLS, but never use proxy or DNS discovery.
        let port = uri
            .port_u16()
            .unwrap_or(if uri.scheme_str() == Some("https") {
                443
            } else {
                80
            });
        let address = SocketAddr::from((self.target, port));
        let socket = bound_socket(&self.binding);
        Box::pin(async move { Ok(TokioIo::new(socket?.connect(address).await?)) })
    }
}

fn bound_socket(binding: &Binding) -> io::Result<TcpSocket> {
    if binding.id.is_empty() || binding.id.contains('\0') || binding.ip.is_unspecified() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let socket = TcpSocket::new_v4()?;
    // Bind both interface and address. A failed bind must never fall back to the default route.
    bind_interface(&socket, binding)?;
    socket.bind((binding.ip, 0).into())?;
    Ok(socket)
}

#[cfg(target_os = "linux")]
fn bind_interface(socket: &TcpSocket, binding: &Binding) -> io::Result<()> {
    if binding.id.len() >= libc::IFNAMSIZ {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    socket.bind_device(Some(binding.id.as_bytes()))
}

#[cfg(target_os = "macos")]
fn bind_interface(socket: &TcpSocket, binding: &Binding) -> io::Result<()> {
    let name = std::ffi::CString::new(binding.id.as_str())?;
    // SAFETY: The CString keeps the NUL-terminated interface name alive for this call.
    let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
    let index = std::num::NonZeroU32::new(index).ok_or_else(io::Error::last_os_error)?;
    socket2::SockRef::from(socket).bind_device_by_index_v4(Some(index))
}

#[cfg(windows)]
fn bind_interface(socket: &TcpSocket, binding: &Binding) -> io::Result<()> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        ConvertInterfaceGuidToLuid, GetUnicastIpAddressEntry, MIB_UNICASTIPADDRESS_ROW,
    };
    use windows_sys::Win32::Networking::WinSock::{
        AF_INET, IP_UNICAST_IF, IPPROTO_IP, IpDadStatePreferred, SOCKADDR_IN, SOCKET, SOCKET_ERROR,
        WSAGetLastError, setsockopt,
    };
    use windows_sys::core::GUID;

    // Interface indices may change after a reconnect. Resolve the saved GUID each time.
    let id = uuid::Uuid::parse_str(&binding.id).map_err(|_| io::ErrorKind::InvalidInput)?;
    let guid = GUID::from_u128(id.as_u128());
    let mut row = MIB_UNICASTIPADDRESS_ROW::default();
    let mut address = SOCKADDR_IN {
        sin_family: AF_INET,
        ..Default::default()
    };
    address.sin_addr.S_un.S_addr = u32::from_ne_bytes(binding.ip.octets());
    row.Address.Ipv4 = address;
    // SAFETY: The GUID and address row live through both lookups. The borrowed socket stays open
    // and the option length matches the four-byte index buffer.
    unsafe {
        let error = ConvertInterfaceGuidToLuid(&guid, &mut row.InterfaceLuid);
        if error != 0 {
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        // Reject a stale address even if it has moved to another interface.
        let error = GetUnicastIpAddressEntry(&mut row);
        if error != 0 {
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        if row.InterfaceIndex == 0 || row.DadState != IpDadStatePreferred {
            return Err(io::ErrorKind::AddrNotAvailable.into());
        }
        // IP_UNICAST_IF expects the IPv4 interface index in network byte order.
        let index = row.InterfaceIndex.to_be_bytes();
        if setsockopt(
            socket.as_raw_socket() as SOCKET,
            IPPROTO_IP,
            IP_UNICAST_IF,
            index.as_ptr(),
            index.len() as i32,
        ) == SOCKET_ERROR
        {
            return Err(io::Error::from_raw_os_error(WSAGetLastError()));
        }
    }
    Ok(())
}

pub(super) struct HttpResponse {
    pub(super) code: u16,
    pub(super) body: String,
    pub(super) next: Option<Url>,
}

/// Each probe owns its connection settings and cookie jar.
pub(super) struct Client {
    http: HttpClient<HttpsConnector<Connector>, Empty<Bytes>>,
    cookies: CookieStore,
}

impl Client {
    pub(super) fn new(binding: &Binding, target: Ipv4Addr) -> anyhow::Result<Self> {
        let tcp = Connector {
            binding: binding.clone(),
            target,
        };
        #[cfg(any(windows, target_os = "macos"))]
        let https = HttpsConnector::from((tcp, hyper_tls::native_tls::TlsConnector::new()?.into()));
        #[cfg(target_os = "linux")]
        let https = hyper_rustls::HttpsConnectorBuilder::new()
            .with_native_roots()?
            .https_or_http()
            .enable_http1()
            .wrap_connector(tcp);
        let http = HttpClient::builder(TokioExecutor::new())
            .pool_max_idle_per_host(0)
            .retry_canceled_requests(false)
            .build(https);
        Ok(Self {
            http,
            cookies: CookieStore::default(),
        })
    }

    pub(super) async fn get(
        &mut self,
        url: &Url,
        page: Option<&Url>,
    ) -> anyhow::Result<HttpResponse> {
        // Include the response body in the timeout so a stalled read cannot hold the probe open.
        tokio::time::timeout(Duration::from_secs(5), self.request(url, page)).await?
    }

    async fn request(&mut self, url: &Url, page: Option<&Url>) -> anyhow::Result<HttpResponse> {
        let mut request = Request::get(url.as_str())
            .header(
                header::USER_AGENT,
                concat!("UESTCLink/", env!("CARGO_PKG_VERSION")),
            )
            .header(header::ACCEPT, "*/*");
        if let Some(page) = page {
            request = request
                .header(header::REFERER, page.as_str())
                .header("X-Requested-With", "XMLHttpRequest");
        }
        let cookies = self
            .cookies
            .get_request_values(url)
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ");
        if !cookies.is_empty() {
            request = request.header(header::COOKIE, cookies);
        }
        let response = self.http.request(request.body(Empty::new())?).await?;
        // Redirects can establish the session before the first successful page response.
        for cookie in response.headers().get_all(header::SET_COOKIE) {
            if let Ok(value) = cookie.to_str() {
                let _ = self.cookies.parse(value, url);
            }
        }
        let code = response.status().as_u16();
        let next = response
            .headers()
            .get(header::LOCATION)
            .and_then(|s| s.to_str().ok())
            .and_then(|s| url.join(s).ok());
        if !response.status().is_success() {
            return Ok(HttpResponse {
                code,
                body: String::new(),
                next,
            });
        }
        anyhow::ensure!(response.body().size_hint().lower() <= LIMIT as u64);
        // Cap the streamed body even if the gateway omits Content-Length.
        let mut body = http_body_util::Limited::new(response.into_body(), LIMIT);
        let mut bytes = Vec::new();
        while let Some(frame) = body.frame().await {
            if let Ok(data) = frame.map_err(io::Error::other)?.into_data() {
                bytes.extend_from_slice(&data);
            }
        }
        Ok(HttpResponse {
            code,
            body: String::from_utf8_lossy(&bytes).into_owned(),
            next,
        })
    }
}

#[cfg(test)]
pub(super) fn loopback() -> Binding {
    #[cfg(target_os = "macos")]
    let id = "lo0".into();
    #[cfg(target_os = "linux")]
    let id = "lo".into();
    #[cfg(windows)]
    let id = {
        let guid = loopback_row().InterfaceGuid;
        uuid::Uuid::from_fields(guid.data1, guid.data2, guid.data3, &guid.data4)
            .braced()
            .to_string()
    };
    Binding {
        id,
        ip: Ipv4Addr::LOCALHOST,
    }
}

#[cfg(all(test, windows))]
fn loopback_row() -> windows_sys::Win32::NetworkManagement::IpHelper::MIB_IF_ROW2 {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetBestInterface, GetIfEntry2, MIB_IF_ROW2,
    };
    let mut row = MIB_IF_ROW2::default();
    let ip = u32::from_ne_bytes(Ipv4Addr::LOCALHOST.octets());
    // SAFETY: Both outputs point into a live, initialized row. The first call sets its index.
    unsafe {
        assert_eq!(GetBestInterface(ip, &mut row.InterfaceIndex), 0);
        assert_eq!(GetIfEntry2(&mut row), 0);
    }
    row
}

#[tokio::test]
async fn socket_is_bound_before_connect() {
    let link = loopback();
    let socket = bound_socket(&link).unwrap();
    assert_eq!(socket.local_addr().unwrap().ip(), link.ip);
    #[cfg(target_os = "linux")]
    assert_eq!(
        socket.device().unwrap().as_deref(),
        Some(link.id.as_bytes())
    );
    #[cfg(target_os = "macos")]
    {
        let index = socket2::SockRef::from(&socket)
            .device_index_v4()
            .unwrap()
            .unwrap();
        // SAFETY: The C string is static and NUL-terminated.
        let expected = unsafe { libc::if_nametoindex(c"lo0".as_ptr()) };
        assert_eq!(index.get(), expected);
    }

    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        use windows_sys::Win32::Networking::WinSock::{
            IP_UNICAST_IF, IPPROTO_IP, SOCKET, getsockopt,
        };
        let mut value = [0; 4];
        let mut len = value.len() as i32;
        // SAFETY: The socket remains open and len is the capacity of the writable option buffer.
        let result = unsafe {
            getsockopt(
                socket.as_raw_socket() as SOCKET,
                IPPROTO_IP,
                IP_UNICAST_IF,
                value.as_mut_ptr(),
                &mut len,
            )
        };
        assert_eq!(result, 0);
        assert_eq!(len, 4);
        assert_eq!(u32::from_be_bytes(value), loopback_row().InterfaceIndex);
    }
}
