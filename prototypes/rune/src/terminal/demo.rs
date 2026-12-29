//! A small local command line for the sample. It has no filesystem,
//! environment, process execution, or network access.
use super::{Devices, Parser};

#[derive(Default)]
pub(super) struct Shell {
    line: Vec<char>,
    cursor: usize,
    history: Vec<String>,
    index: usize,
}

const PROMPT: &str = "\x1b[1;32msaturn\x1b[0m \x1b[34m~/saturn\x1b[0m $ ";

impl Shell {
    pub fn start(&mut self, parser: &mut Parser<Devices>) {
        parser.process(b"Saturn sample terminal. Type help for local commands.\r\n");
        parser.process(PROMPT.as_bytes());
    }

    fn execute(&mut self, parser: &mut Parser<Devices>) {
        let command = self.line.iter().collect::<String>();
        self.line.clear();
        self.cursor = 0;
        if !command.is_empty() {
            self.history.push(command.clone());
        }
        self.index = self.history.len();
        parser.process(b"\r\n");
        let text = command.trim();
        let reply = match text {
            "" | "echo" => String::new(),
            "help" => "help  clear  pwd  ls  echo <text>  history".into(),
            "pwd" => "/home/demo/saturn".into(),
            "ls" => "Cargo.toml  README.md  crates  packages  prototypes".into(),
            "history" => self.history.join("\r\n"),
            "clear" => {
                parser.process(b"\x1b[2J\x1b[H");
                String::new()
            }
            _ if text.starts_with("echo ") => text[5..].to_string(),
            _ => "Sample only. Type help for available commands.".into(),
        };
        if !reply.is_empty() {
            parser.process(reply.as_bytes());
            parser.process(b"\r\n");
        }
        parser.process(PROMPT.as_bytes());
    }

    fn redraw(&self, parser: &mut Parser<Devices>) {
        parser.process(b"\r\x1b[2K");
        parser.process(PROMPT.as_bytes());
        parser.process(self.line.iter().collect::<String>().as_bytes());
        let back = self.line.len() - self.cursor;
        if back > 0 {
            parser.process(format!("\x1b[{back}D").as_bytes());
        }
    }

    pub fn input(&mut self, parser: &mut Parser<Devices>, text: &str) {
        match text {
            "\x1b[A" | "\x1b[B" => {
                self.index = if text.ends_with('A') {
                    self.index.saturating_sub(1)
                } else {
                    (self.index + 1).min(self.history.len())
                };
                self.line = self
                    .history
                    .get(self.index)
                    .map(|s| s.chars().collect())
                    .unwrap_or_default();
                self.cursor = self.line.len();
            }
            "\x1b[C" => self.cursor = (self.cursor + 1).min(self.line.len()),
            "\x1b[D" => self.cursor = self.cursor.saturating_sub(1),
            "\x1b[H" | "\x01" => self.cursor = 0,
            "\x1b[F" | "\x05" => self.cursor = self.line.len(),
            "\x1b[3~" if self.cursor < self.line.len() => {
                self.line.remove(self.cursor);
            }
            _ if text.starts_with('\x1b') => return,
            _ => {
                for ch in text.chars() {
                    match ch {
                        '\r' | '\n' => {
                            self.redraw(parser);
                            self.execute(parser);
                        }
                        '\x7f' | '\x08' if self.cursor > 0 => {
                            self.cursor -= 1;
                            self.line.remove(self.cursor);
                        }
                        '\x03' | '\x15' => {
                            self.line.clear();
                            self.cursor = 0;
                            if ch == '\x03' {
                                parser.process(b"^C\r\n");
                            }
                        }
                        '\x0c' => parser.process(b"\x1b[2J\x1b[H"),
                        _ if !ch.is_control() => {
                            self.line.insert(self.cursor, ch);
                            self.cursor += 1;
                        }
                        _ => {}
                    }
                }
            }
        }
        self.redraw(parser);
    }
}
