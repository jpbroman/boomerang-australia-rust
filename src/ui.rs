//! Presentation seam for the network client, analogous to C++ `ClientUi`.
//!
//! The protocol loop only depends on this trait, so a graphical UI can be
//! substituted without changing socket handling.

use std::io::{self, Write};

use crate::protocol::{render_prompt, Prompt};

pub trait ClientUi {
    /// Plain message frame (`M`, legacy or structured).
    fn show(&mut self, message: &str);

    /// Legacy question frame (`Q`): display the text and return an answer.
    fn ask(&mut self, prompt: &str) -> Result<String, String>;

    /// Structured prompt frame (`P`). The default renders the legacy text.
    fn ask_prompt(&mut self, prompt: &Prompt) -> Result<String, String> {
        self.ask(&render_prompt(prompt))
    }

    /// Game finished (`F`).
    fn finished(&mut self);
}

/// The original terminal behaviour: print frames and read a line of input.
pub struct TerminalUi;

impl TerminalUi {
    pub fn new() -> Self {
        Self
    }
}

impl Default for TerminalUi {
    fn default() -> Self {
        Self::new()
    }
}

impl ClientUi for TerminalUi {
    fn show(&mut self, message: &str) {
        print!("{}", message);
        let _ = io::stdout().flush();
    }

    fn ask(&mut self, prompt: &str) -> Result<String, String> {
        print!("{}", prompt);
        let _ = io::stdout().flush();
        let mut answer = String::new();
        if io::stdin().read_line(&mut answer).unwrap_or(0) == 0 {
            return Err("Console input closed.".to_owned());
        }
        if answer.ends_with('\n') {
            answer.pop();
        }
        Ok(answer)
    }

    fn finished(&mut self) {}
}
