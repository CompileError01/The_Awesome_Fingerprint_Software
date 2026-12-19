// Where the backend lives. The host is taken from the address the panel was
// opened with, so the panel works from other devices (e.g. a phone) too.
// Change the port here if the backend's Rocket.toml port changes.
const BACKEND_PORT: u16 = 8000;

// Port the door controllers listen on.
pub const DOOR_PORT: u16 = 8000;

pub fn api(path: &str) -> String {
    let host = web_sys::window()
        .and_then(|window| window.location().hostname().ok())
        .filter(|host| !host.is_empty())
        .unwrap_or_else(|| "127.0.0.1".to_string());

    format!("https://{host}:{BACKEND_PORT}{path}")
}
