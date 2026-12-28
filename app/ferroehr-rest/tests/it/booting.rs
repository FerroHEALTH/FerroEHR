// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The API address while the server boots: a live process that is not ready, and
//! nothing served. No openEHR spec governs a boot: our own design.

use std::net::SocketAddr;

use ferroehr_rest::booting::Booting;
use ferrohealth_server::section::ServerSection;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use crate::common::BASE;

/// The status line of `GET path` at `address`.
async fn status(address: SocketAddr, path: &str) -> String {
    let mut socket = TcpStream::connect(address).await.expect("connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    socket
        .write_all(request.as_bytes())
        .await
        .expect("the request");
    let mut answer = String::new();
    socket
        .read_to_string(&mut answer)
        .await
        .expect("the answer");
    answer.lines().next().unwrap_or_default().to_owned()
}

/// A booting server answers liveness, withdraws readiness and serves no EHR, and
/// leaves the address to the API.
#[tokio::test]
async fn a_booting_server_is_live_and_not_ready() {
    let section = ServerSection {
        listen: "127.0.0.1:0".parse().expect("an address"),
        ..ServerSection::default()
    };
    let booting = Booting::listen(&section).await.expect("the listener");
    let address = booting.address();
    for (path, expected) in [
        ("/health/liveness".to_owned(), "HTTP/1.1 200 OK"),
        (
            "/health/readiness".to_owned(),
            "HTTP/1.1 503 Service Unavailable",
        ),
        (
            format!("{BASE}/ehr/7d44b88c-4199-4bad-97dc-d78268e01398"),
            "HTTP/1.1 503 Service Unavailable",
        ),
    ] {
        assert_eq!(status(address, &path).await, expected, "{path}");
    }
    booting.finish().await.expect("the listener ends");
    TcpListener::bind(address)
        .await
        .expect("the address is free for the API");
}
