use crate::error::AppError;
use crate::util::terminal_safe;
use serde::Serialize;
use serde_json::{Value, json};
use std::io::Write;

#[derive(Clone, Debug)]
pub struct Emitter {
    json: bool,
}

impl Emitter {
    pub fn new(json: bool) -> Self {
        Self { json }
    }

    pub fn is_json(&self) -> bool {
        self.json
    }

    pub fn status(&self, event: &str, data: impl Serialize, human: impl AsRef<str>) {
        if self.json {
            self.json_line(event, data);
        } else {
            eprintln!("{}", human.as_ref());
        }
    }

    pub fn result(&self, event: &str, data: impl Serialize, human: impl AsRef<str>) {
        if self.json {
            self.json_line(event, data);
        } else {
            println!("{}", human.as_ref());
        }
    }

    pub fn error(&self, error: &AppError) {
        if self.json {
            self.json_line(
                "error",
                json!({
                    "message": error.to_string(),
                    "exitCode": error.exit_code(),
                }),
            );
        } else {
            eprintln!("error: {}", terminal_safe(&error.to_string(), true));
        }
    }

    fn json_line(&self, event: &str, data: impl Serialize) {
        let data = serde_json::to_value(data)
            .unwrap_or_else(|error| json!({ "serializationError": error.to_string() }));
        let mut object = match data {
            Value::Object(object) => object,
            value => {
                let mut object = serde_json::Map::new();
                object.insert("data".to_string(), value);
                object
            }
        };
        object.insert("event".to_string(), Value::String(event.to_string()));
        let mut stdout = std::io::stdout().lock();
        let _ = serde_json::to_writer(&mut stdout, &Value::Object(object));
        let _ = stdout.write_all(b"\n");
        let _ = stdout.flush();
    }
}
