//! TCP server/client with the C++-compatible length-prefixed text protocol.

use std::cell::RefCell;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;

use crate::game::{self, number, Exchange};
use crate::rng::Mt19937;

const PORT: u16 = 2048;
const MAX_FRAME: usize = 65536;

struct Socket {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
}

impl Socket {
    fn new(stream: TcpStream) -> io::Result<Self> {
        let writer = stream.try_clone()?;
        Ok(Self {
            reader: BufReader::new(stream),
            writer,
        })
    }

    fn send_frame(&mut self, kind: char, payload: &str) -> bool {
        if payload.len() > MAX_FRAME {
            return false;
        }
        let header = format!("{}{}\n", kind, payload.len());
        self.write_all(header.as_bytes()) && self.write_all(payload.as_bytes())
    }

    fn write_all(&mut self, mut bytes: &[u8]) -> bool {
        while !bytes.is_empty() {
            match self.writer.write(bytes) {
                Ok(0) => return false,
                Ok(sent) => bytes = &bytes[sent..],
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return false,
            }
        }
        true
    }

    fn receive_frame(&mut self) -> Option<(char, String)> {
        let mut header = String::new();
        if self.reader.read_line(&mut header).ok()? == 0 || !header.ends_with('\n') {
            return None;
        }
        header.pop();
        if header.len() < 2 || header.len() > 7 {
            return None;
        }
        let kind = header.as_bytes()[0] as char;
        let size = number(&header[1..]);
        if size < 0 || size as usize > MAX_FRAME {
            return None;
        }
        let mut payload = vec![0u8; size as usize];
        self.reader.read_exact(&mut payload).ok()?;
        Some((kind, String::from_utf8_lossy(&payload).into_owned()))
    }
}

struct ClientExchange {
    socket: Rc<RefCell<Socket>>,
}

impl Exchange for ClientExchange {
    fn send(&mut self, message: &str, answer: Option<&mut String>) -> bool {
        let mut socket = self.socket.borrow_mut();
        let kind = if answer.is_some() { 'Q' } else { 'M' };
        if !socket.send_frame(kind, message) {
            return false;
        }
        match answer {
            Some(answer) => match socket.receive_frame() {
                Some(('A', value)) => {
                    *answer = value;
                    true
                }
                _ => false,
            },
            None => true,
        }
    }
}

pub fn run_client(host: &str) -> Result<(), String> {
    let stream = TcpStream::connect((host, PORT))
        .map_err(|error| format!("Could not connect to {} on port {}: {}", host, PORT, error))?;
    let mut socket = Socket::new(stream).map_err(|error| error.to_string())?;

    loop {
        match socket.receive_frame() {
            Some(('F', payload)) if payload.is_empty() => return Ok(()),
            Some((kind @ ('Q' | 'M'), message)) => {
                print!("{}", message);
                let _ = io::stdout().flush();
                if kind == 'Q' {
                    let mut answer = String::new();
                    if io::stdin().read_line(&mut answer).unwrap_or(0) == 0 {
                        return Err("Console input closed.".to_owned());
                    }
                    if answer.ends_with('\n') {
                        answer.pop();
                    }
                    if !socket.send_frame('A', &answer) {
                        break;
                    }
                }
            }
            Some(_) => return Err("Unexpected server message.".to_owned()),
            None => break,
        }
    }
    Err("Connection closed before the game ended.".to_owned())
}

pub fn run_server(humans: usize, bots: usize) -> Result<(), String> {
    let mut players: Vec<Box<dyn Exchange>> = Vec::new();
    let mut clients: Vec<Rc<RefCell<Socket>>> = Vec::new();

    if humans > 0 {
        let listener = TcpListener::bind(("0.0.0.0", PORT)).map_err(|error| error.to_string())?;
        println!("Waiting for {} players on port {}...", humans, PORT);
        let _ = io::stdout().flush();

        for index in 0..humans {
            let (stream, _) = listener.accept().map_err(|error| error.to_string())?;
            let socket = Rc::new(RefCell::new(
                Socket::new(stream).map_err(|error| error.to_string())?,
            ));
            if socket
                .borrow_mut()
                .send_frame('M', &format!("Connected as Player {}.\n", index))
            {
                println!("Player {} connected.", index);
                let _ = io::stdout().flush();
            }
            clients.push(Rc::clone(&socket));
            players.push(Box::new(ClientExchange { socket }));
        }
    }

    let stdout = io::stdout();
    let mut log = stdout.lock();
    let mut rng = Mt19937::from_entropy();
    game::play(bots, players, &mut log, &mut rng)?;

    for client in clients {
        client.borrow_mut().send_frame('F', "");
    }
    Ok(())
}
