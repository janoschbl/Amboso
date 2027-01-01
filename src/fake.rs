//! A server for tests.

/// Answers every request of a test with what `answer` makes of its first line and its body.
pub fn serve(answer: impl Fn(&str, &[u8]) -> String + Send + Sync + 'static) -> String {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let answer = std::sync::Arc::new(answer);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (mut stream, answer) = (stream.unwrap(), answer.clone());
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") {
                    if reader.read_line(&mut head).unwrap_or(0) == 0 {
                        return;
                    }
                }
                let size = head.lines().find_map(|line| {
                    line.to_lowercase().strip_prefix("content-length: ").and_then(|size| size.parse().ok())
                });
                let mut body = vec![0; size.unwrap_or(0)];
                reader.read_exact(&mut body).unwrap();
                let text = answer(head.lines().next().unwrap(), &body);
                // No answer stands for a server that fails.
                let status = if text.is_empty() { 500 } else { 200 };
                let size = text.len();
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n{text}"
                );
            });
        }
    });
    base
}
