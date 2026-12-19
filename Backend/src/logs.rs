use rocket::http::{CookieJar, Status};
use rocket::serde::json::Json;
use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

// When a log file grows past this size, the oldest half is dropped.
const MAX_LOG_BYTES: u64 = 512 * 1024;

#[derive(Serialize)]
pub struct LogEntry {
    time: String,
    doer: String,
    event: String,
}

#[derive(Clone, Copy)]
pub enum LogKind {
    Auth,
    Conf,
}

impl LogKind {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            "auth" => Some(LogKind::Auth),
            "conf" => Some(LogKind::Conf),
            _ => None,
        }
    }

    fn file_name(self) -> &'static str {
        match self {
            LogKind::Auth => "Auth.log",
            LogKind::Conf => "Conf.log",
        }
    }
}

fn logs_directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("Database")
        .join("Logs")
}

fn log_path(kind: LogKind) -> PathBuf {
    logs_directory().join(kind.file_name())
}

// Tabs and newlines would break the one-line-per-entry format.
fn clean(value: &str) -> String {
    value.replace(['\t', '\r', '\n'], " ")
}

pub fn write_log(kind: LogKind, event: &str, doer: &str) {
    let time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    println!("[{time}] {doer} - {event}");

    let directory = logs_directory();
    if fs::create_dir_all(&directory).is_err() {
        return;
    }

    let path = log_path(kind);
    trim_if_too_large(&path);

    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{time}\t{}\t{}", clean(doer), clean(event));
    }
}

fn trim_if_too_large(path: &PathBuf) {
    let too_large = fs::metadata(path)
        .map(|meta| meta.len() > MAX_LOG_BYTES)
        .unwrap_or(false);

    if !too_large {
        return;
    }

    if let Ok(content) = fs::read_to_string(path) {
        let lines: Vec<&str> = content.lines().collect();
        let kept = lines[lines.len() / 2..].join("\n") + "\n";
        let _ = fs::write(path, kept);
    }
}

fn read_entries(kind: LogKind) -> Vec<LogEntry> {
    let content = fs::read_to_string(log_path(kind)).unwrap_or_default();

    content
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            Some(LogEntry {
                time: parts.next()?.to_string(),
                doer: parts.next()?.to_string(),
                event: parts.next()?.to_string(),
            })
        })
        .collect()
}

// Newest entries first. `limit` caps how many are returned.
#[get("/logs/<kind>?<limit>")]
pub fn get_logs(
    kind: &str,
    limit: Option<usize>,
    cookies: &CookieJar<'_>,
) -> Result<Json<Vec<LogEntry>>, Status> {
    crate::check_session(cookies)?;
    let kind = LogKind::from_name(kind).ok_or(Status::NotFound)?;

    let mut entries = read_entries(kind);
    entries.reverse();
    entries.truncate(limit.unwrap_or(500).min(5000));

    Ok(Json(entries))
}

#[delete("/logs/<kind>")]
pub fn clear_logs(kind: &str, cookies: &CookieJar<'_>) -> Status {
    if let Err(status) = crate::check_session(cookies) {
        return status;
    }

    let Some(kind) = LogKind::from_name(kind) else {
        return Status::NotFound;
    };

    match fs::write(log_path(kind), "") {
        Ok(_) => {
            // The clear itself is recorded in the fresh file.
            write_log(
                kind,
                &format!("Cleared {} log", kind.file_name()),
                &crate::get_doer(cookies),
            );
            Status::Ok
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Status::Ok,
        Err(_) => Status::InternalServerError,
    }
}
