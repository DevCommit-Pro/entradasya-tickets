use std::{
    env,
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    process,
    time::Duration,
};

fn main() {
    let Some(url) = env::args().nth(1) else {
        process::exit(2)
    };
    let Some(address) = url.strip_prefix("http://") else {
        process::exit(2)
    };
    let Some((authority, path)) = address.split_once('/') else {
        process::exit(2)
    };
    let Ok(addresses) = authority.to_socket_addrs() else {
        process::exit(1)
    };
    let Some(mut stream) = addresses
        .into_iter()
        .find_map(|address| TcpStream::connect_timeout(&address, Duration::from_secs(2)).ok())
    else {
        process::exit(1)
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    if write!(
        stream,
        "GET /{path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n"
    )
    .is_err()
    {
        process::exit(1);
    }
    let mut status = [0; 12];
    if stream.read_exact(&mut status).is_err()
        || !status.starts_with(b"HTTP/1.")
        || &status[9..12] < b"200"
        || &status[9..12] >= b"300"
    {
        process::exit(1);
    }
    let mut discard = [0; 512];
    let _ = stream.read(&mut discard);
}
