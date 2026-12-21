use super::{Config, Duration, Result, model::World};
use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::Instant,
};

pub(super) struct Server {
    pub url: String,
    handle: Option<thread::JoinHandle<()>>,
}
impl Server {
    pub fn start(c: Config) -> Result<Self> {
        let socket = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}", socket.local_addr()?);
        let world = Arc::new(Mutex::new(World::default()));
        let start = Instant::now();
        let handle = thread::spawn(move || {
            for conn in socket.incoming().flatten() {
                let mut input = BufReader::new(conn);
                let _ = input
                    .get_ref()
                    .set_read_timeout(Some(Duration::from_secs(3)));
                let mut line = String::new();
                if input.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let search = line.contains("query=");
                let state = world.clone();
                let config = c.clone();
                thread::spawn(move || {
                    while !line.trim().is_empty() {
                        line.clear();
                        if input.read_line(&mut line).unwrap_or(0) == 0 {
                            return;
                        }
                    }
                    let r = state.lock().unwrap().respond(
                        &config,
                        start.elapsed().as_millis() as u64,
                        search,
                    );
                    thread::sleep(Duration::from_millis(r.delay));
                    if r.status == 0 {
                        return;
                    }
                    let mut header = if r.retry > 0 {
                        format!("Retry-After: {}\r\n", r.retry)
                    } else {
                        String::new()
                    };
                    if r.status == 503 {
                        header.push_str(&format!(
                            "X-RateLimit-Zone: {}\r\n",
                            super::model::zone(&config)
                        ));
                    }
                    let _ = write!(
                        input.get_mut(),
                        "HTTP/1.1 {} Test\r\n{header}Content-Length: 2\r\nConnection: close\r\n\r\n{{}}",
                        r.status
                    );
                });
            }
        });
        Ok(Self {
            url,
            handle: Some(handle),
        })
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        if let Ok(stream) = TcpStream::connect(&self.url[7..]) {
            drop(stream);
            let _ = self.handle.take().unwrap().join();
        }
    }
}
