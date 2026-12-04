//! Serves the four callback pages on `127.0.0.1:<--port>` (default 47311)
//! at `/connected`, `/not-confirmed`, `/denied` and `/failed`, relaying the
//! status, headers and body `callback_page` builds. Any other path is 404.
//!
//! `cargo run --example callback_pages -- --port 47311`

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};

use mcp_client::functions::{CallbackOutcome, HttpReply, callback_page};

fn port() -> u16 {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == "--port")
        .and_then(|i| args.get(i + 1))
        .map(|p| p.parse().expect("--port takes a port number"))
        .unwrap_or(47311)
}

fn outcome(path: &str) -> Option<CallbackOutcome> {
    match path {
        "/connected" => Some(CallbackOutcome::Connected),
        "/not-confirmed" => Some(CallbackOutcome::NotConfirmed),
        "/denied" => Some(CallbackOutcome::Denied),
        "/failed" => Some(CallbackOutcome::Failed),
        _ => None,
    }
}

fn write_reply(stream: &mut TcpStream, reply: &HttpReply) -> std::io::Result<()> {
    let reason = if reply.status_code == 200 {
        "OK"
    } else {
        "Not Found"
    };
    let mut head = format!("HTTP/1.1 {} {reason}\r\n", reply.status_code);
    for (name, value) in &reply.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!(
        "content-length: {}\r\nconnection: close\r\n\r\n",
        reply.body.len()
    ));
    stream.write_all(head.as_bytes())?;
    stream.write_all(reply.body.as_bytes())?;
    stream.flush()
}

fn serve(mut stream: TcpStream) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    // Drain the headers so the client sees a full exchange.
    let mut line = String::new();
    while reader.read_line(&mut line)? > 2 {
        line.clear();
    }
    let target = request_line.split_whitespace().nth(1).unwrap_or("/");
    let path = target.split('?').next().unwrap_or(target);
    let reply = match outcome(path) {
        Some(outcome) => callback_page(outcome),
        None => HttpReply {
            status_code: 404,
            headers: Default::default(),
            body: String::new(),
        },
    };
    write_reply(&mut stream, &reply)
}

fn main() -> std::io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port()))?;
    println!(
        "serving the callback pages on http://{}",
        listener.local_addr()?
    );
    for stream in listener.incoming() {
        if let Err(e) = stream.and_then(serve) {
            eprintln!("request failed: {e}");
        }
    }
    Ok(())
}
