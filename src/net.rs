//! TCP server/client with the C++-compatible frame transport.
//!
//! Legacy clients use `M` / `Q` / `A` / `F` text frames. Clients that send a
//! v1 `H` hello frame get JSON `M` / `P` / `A` / `F` frames instead.

use std::cell::RefCell;
use std::io::{self, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;

use crate::game::{self, Exchange};
use crate::protocol::{
    self, Answer, Finish, Hello, Message, Prompt, PromptMode, RawFrame, HELLO_TIMEOUT, PORT,
};
use crate::rng::Mt19937;

pub use crate::ui::{ClientUi, TerminalUi};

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
        let frame = match protocol::encode_frame(kind, payload) {
            Ok(frame) => frame,
            Err(_) => return false,
        };
        self.write_all(&frame)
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

    fn receive_frame(&mut self) -> Option<RawFrame> {
        protocol::decode_frame(&mut self.reader).ok().flatten()
    }
}

/// Bridges one connection to the game engine.
struct ClientExchange {
    socket: Rc<RefCell<Socket>>,
    structured: bool,
    next_prompt: usize,
}

impl ClientExchange {
    fn new(socket: Rc<RefCell<Socket>>, structured: bool) -> Self {
        Self {
            socket,
            structured,
            next_prompt: 0,
        }
    }

    fn next_id(&mut self) -> String {
        self.next_prompt += 1;
        format!("p{}", self.next_prompt)
    }

    fn send_message(&mut self, message: &str) -> bool {
        let payload = if self.structured {
            Message {
                text: message.to_owned(),
            }
            .to_json()
        } else {
            message.to_owned()
        };
        self.socket.borrow_mut().send_frame('M', &payload)
    }

    fn ask_legacy(&mut self, prompt: &Prompt, error: Option<&str>, answer: &mut String) -> bool {
        let mut text = String::new();
        if let Some(error) = error {
            text.push_str(error);
            text.push(' ');
        }
        text.push_str(&protocol::render_prompt(prompt));
        if !self.socket.borrow_mut().send_frame('Q', &text) {
            return false;
        }
        match self.socket.borrow_mut().receive_frame() {
            Some(RawFrame { kind: 'A', payload }) => {
                *answer = payload;
                true
            }
            _ => false,
        }
    }

    fn ask_structured(&mut self, prompt: &Prompt, initial_error: Option<&str>) -> Option<String> {
        let mut error = initial_error.map(str::to_owned);
        loop {
            if let Some(message) = error.take() {
                if !self.send_message(&format!("{}\n", message)) {
                    return None;
                }
            }
            let id = self.next_id();
            let mut wire_prompt = prompt.clone();
            wire_prompt.id = id.clone();
            if !self
                .socket
                .borrow_mut()
                .send_frame('P', &wire_prompt.to_json())
            {
                return None;
            }
            let frame = self.socket.borrow_mut().receive_frame();
            match frame {
                Some(RawFrame { kind: 'A', payload }) => match Answer::from_json(&payload) {
                    Ok(reply) if reply.id == id => {
                        match protocol::validate_answer(prompt, &reply.value) {
                            Ok(value) => return Some(value),
                            Err(_) => error = Some(protocol::invalid_answer_message(prompt)),
                        }
                    }
                    _ => error = Some("Answer does not match the prompt.".to_owned()),
                },
                _ => return None,
            }
        }
    }

    fn finish(&mut self) {
        let payload = if self.structured {
            Finish {
                text: "Game finished.".to_owned(),
            }
            .to_json()
        } else {
            String::new()
        };
        self.socket.borrow_mut().send_frame('F', &payload);
    }
}

/// `Exchange` is a trait object in the engine; this handle shares the
/// connection with the final `F` sender.
struct ClientHandle {
    exchange: Rc<RefCell<ClientExchange>>,
}

impl Exchange for ClientExchange {
    fn send(&mut self, message: &str, answer: Option<&mut String>) -> bool {
        if answer.is_none() {
            return self.send_message(message);
        }
        // Structured clients never receive Q frames, but handle an unexpected
        // answer request as a text prompt rather than emitting legacy text.
        let prompt = Prompt {
            id: String::new(),
            title: message.trim_end_matches('\n').to_owned(),
            mode: PromptMode::Text,
            choices: Vec::new(),
            allow_text: true,
        };
        let answer = answer.expect("checked above");
        self.ask(&prompt, None, answer)
    }

    fn ask(&mut self, prompt: &Prompt, error: Option<&str>, answer: &mut String) -> bool {
        if !self.structured {
            return self.ask_legacy(prompt, error, answer);
        }
        match self.ask_structured(prompt, error) {
            Some(value) => {
                *answer = value;
                true
            }
            None => false,
        }
    }
}

impl Exchange for ClientHandle {
    fn send(&mut self, message: &str, answer: Option<&mut String>) -> bool {
        self.exchange.borrow_mut().send(message, answer)
    }

    fn ask(&mut self, prompt: &Prompt, error: Option<&str>, answer: &mut String) -> bool {
        self.exchange.borrow_mut().ask(prompt, error, answer)
    }
}

/// Run a terminal client. Exposed separately for alternate UIs.
pub fn run_client(host: &str, structured: bool) -> Result<(), String> {
    let mut ui = TerminalUi::new();
    run_client_with_ui(host, &mut ui, structured)
}

pub fn run_client_with_ui(
    host: &str,
    ui: &mut dyn ClientUi,
    structured: bool,
) -> Result<(), String> {
    let stream = TcpStream::connect((host, PORT))
        .map_err(|error| format!("Could not connect to {} on port {}: {}", host, PORT, error))?;
    let mut socket = Socket::new(stream).map_err(|error| error.to_string())?;

    if structured {
        let hello = Hello {
            v: 1,
            structured: true,
            ui: "terminal".to_owned(),
        };
        if !socket.send_frame('H', &hello.to_json()) {
            return Err("Could not send hello frame.".to_owned());
        }
    }

    loop {
        match socket.receive_frame() {
            Some(RawFrame { kind: 'F', .. }) => {
                ui.finished();
                return Ok(());
            }
            Some(RawFrame { kind: 'M', payload }) => {
                match Message::from_json(&payload) {
                    Ok(message) => ui.show(&message.text),
                    Err(_) => ui.show(&payload),
                }
            }
            Some(RawFrame { kind: 'Q', payload }) => {
                let answer = ui.ask(&payload)?;
                if !socket.send_frame('A', &answer) {
                    break;
                }
            }
            Some(RawFrame { kind: 'P', payload }) => {
                let prompt = Prompt::from_json(&payload)
                    .map_err(|error| format!("Invalid prompt frame: {}", error))?;
                let value = ui.ask_prompt(&prompt)?;
                let answer = Answer {
                    id: prompt.id.clone(),
                    value,
                };
                if !socket.send_frame('A', &answer.to_json()) {
                    break;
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
    let mut clients: Vec<Rc<RefCell<ClientExchange>>> = Vec::new();

    if humans > 0 {
        let listener = TcpListener::bind(("0.0.0.0", PORT)).map_err(|error| error.to_string())?;
        println!("Waiting for {} players on port {}...", humans, PORT);
        let _ = io::stdout().flush();

        for index in 0..humans {
            let (stream, _) = listener.accept().map_err(|error| error.to_string())?;
            let mut socket = Socket::new(stream).map_err(|error| error.to_string())?;
            let hello = protocol::detect_hello(&mut socket.reader, HELLO_TIMEOUT)
                .map_err(|error| error.to_string())?;
            let structured = hello.is_some();
            let socket = Rc::new(RefCell::new(socket));

            let connected = format!("Connected as Player {}.\n", index);
            let payload = if structured {
                Message { text: connected }.to_json()
            } else {
                connected
            };
            if socket.borrow_mut().send_frame('M', &payload) {
                println!("Player {} connected.", index);
                let _ = io::stdout().flush();
            }

            let exchange = Rc::new(RefCell::new(ClientExchange::new(
                Rc::clone(&socket),
                structured,
            )));
            clients.push(Rc::clone(&exchange));
            players.push(Box::new(ClientHandle { exchange }));
        }
    }

    let stdout = io::stdout();
    let mut log = stdout.lock();
    let mut rng = Mt19937::from_entropy();
    game::play(bots, players, &mut log, &mut rng)?;

    for client in clients {
        client.borrow_mut().finish();
    }
    Ok(())
}
