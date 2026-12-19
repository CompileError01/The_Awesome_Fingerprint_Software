#[macro_use]
extern crate rocket;

mod doors;
mod logs;
mod sync;

use rocket::fs::TempFile;
use rocket::http::{Cookie, CookieJar, SameSite, Status};
use rocket::serde::json::Json;
use rocket_cors::{AllowedHeaders, AllowedOrigins, CorsOptions};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct PanelUser {
    username: String,
    password_hash: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
struct DaySchedule {
    #[serde(default)]
    enabled: bool,
    #[serde(default = "default_start_time")]
    start: String,
    #[serde(default = "default_end_time")]
    end: String,
}

fn default_start_time() -> String {
    "09:00".to_string()
}

fn default_end_time() -> String {
    "17:00".to_string()
}

fn default_schedule() -> [DaySchedule; 7] {
    std::array::from_fn(|_| DaySchedule {
        enabled: false,
        start: default_start_time(),
        end: default_end_time(),
    })
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DoorAccess {
    #[serde(alias = "door_id")]
    door_id: u32,
    #[serde(default, alias = "always_allowed")]
    always_allowed: bool,
    #[serde(default = "default_schedule")]
    schedule: [DaySchedule; 7],
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct User {
    id: u32,
    #[serde(alias = "first_name")]
    first_name: String,
    #[serde(alias = "last_name")]
    last_name: String,
    #[serde(default, alias = "is_admin")]
    is_admin: bool,
    #[serde(default, alias = "is_group_leader")]
    is_group_leader: bool,
    // ISO date: YYYY-MM-DD. None means the account does not expire.
    #[serde(default, alias = "expires_on")]
    expires_on: Option<String>,
    #[serde(default, alias = "door_access")]
    door_access: Vec<DoorAccess>,
    // One ID per enrolled finger. A finger ID is unique across all users and
    // is also the name of the template file (`Database/Fingerprints/<id>.bin`).
    // Only the finger routes change this list; editing a user keeps it as is.
    #[serde(default, alias = "finger_ids")]
    finger_ids: Vec<u32>,
    // Minutes the door stays open when a group leader presses the button.
    #[serde(default, alias = "open_duration")]
    open_duration: u32,
}

#[get("/get-auth-state")]
fn get_auth_state(cookies: &CookieJar<'_>) -> Status {
    if check_session(cookies).is_ok() {
        Status::Ok
    } else {
        Status::Unauthorized
    }
}

#[post("/verify-login", data = "<data>")]
fn verify_login(data: Json<PanelUser>, cookies: &CookieJar<'_>) -> Status {
    let username = data.username.clone();
    let password_hash = data.password_hash.clone();

    for user_file in get_panel_users_file_names() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("PanelUsers")
            .join(user_file);

        let file_content = match fs::read_to_string(path) {
            Ok(content) => content,
            Err(_) => continue,
        };

        let user = match serde_json::from_str::<PanelUser>(&file_content) {
            Ok(user) => user,
            Err(_) => continue,
        };

        if username == user.username && password_hash == user.password_hash {
            let cookie = Cookie::build(("session", "valid_session_cookie"))
                .path("/")
                .http_only(true)
                .secure(true)
                .same_site(SameSite::Lax)
                .max_age(cookie::time::Duration::seconds(60 * 60));
            cookies.add_private(cookie);

            let doer_cookie = Cookie::build(("doer", username.clone()))
                .path("/")
                .http_only(true)
                .secure(true)
                .same_site(SameSite::Lax)
                .max_age(cookie::time::Duration::seconds(60 * 60));
            cookies.add_private(doer_cookie);

            log_auth("Login granted".to_string(), username);
            return Status::Ok;
        }
    }

    log_auth("Login denied".to_string(), username);
    Status::Unauthorized
}

#[get("/users-data")]
fn users_data(cookies: &CookieJar<'_>) -> Result<Json<Vec<User>>, Status> {
    check_session(cookies)?;

    let directory = users_directory();
    let entries = fs::read_dir(&directory).map_err(|_| Status::InternalServerError)?;
    let mut users = Vec::<User>::new();

    for entry in entries.flatten() {
        let path = entry.path();

        if path.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }

        let content = match fs::read_to_string(path) {
            Ok(value) => value,
            Err(_) => continue,
        };

        if let Ok(user) = serde_json::from_str::<User>(&content) {
            users.push(user);
        }
    }

    users.sort_by_key(|user| user.id);
    Ok(Json(users))
}

#[put("/add-user/<id>", data = "<user>")]
fn add_user(id: u32, user: Json<User>, cookies: &CookieJar<'_>) -> Status {
    if let Err(status) = check_session(cookies) {
        return status;
    }

    if id == 0 || user.id != id {
        return Status::BadRequest;
    }

    if fs::create_dir_all(users_directory()).is_err() {
        return Status::InternalServerError;
    }

    if users_directory().join(format!("{id}.json")).exists() {
        return Status::Conflict;
    }

    // Fingers are only added by enrolling them, never by the add request.
    let mut new_user = (*user).clone();
    new_user.finger_ids.clear();

    if write_user(&new_user).is_err() {
        return Status::InternalServerError;
    }

    log(format!("Added user: {id}"), get_doer(cookies));
    sync::notify_doors(format!("user {id} added"));
    Status::Ok
}

#[delete("/delete-user/<id>")]
fn delete_user(id: u32, cookies: &CookieJar<'_>) -> Status {
    if let Err(status) = check_session(cookies) {
        return status;
    }

    let path = users_directory().join(format!("{id}.json"));
    let finger_ids = read_user(id).map(|user| user.finger_ids).unwrap_or_default();

    match fs::remove_file(path) {
        Ok(_) => {
            for finger_id in finger_ids {
                let _ = fs::remove_file(finger_path(finger_id));
            }
            // Template location used before users could have several fingers.
            let _ = fs::remove_file(users_directory().join(format!("{id}.bin")));
            log(format!("Deleted user: {id}"), get_doer(cookies));
            sync::notify_doors(format!("user {id} deleted"));
            Status::Ok
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Status::NotFound,
        Err(_) => Status::InternalServerError,
    }
}

#[post("/edit-user/<id>", data = "<user>")]
fn edit_user(id: u32, user: Json<User>, cookies: &CookieJar<'_>) -> Status {
    if let Err(status) = check_session(cookies) {
        return status;
    }

    if user.id != id || id == 0 {
        return Status::BadRequest;
    }

    let Some(stored) = read_user(id) else {
        return Status::NotFound;
    };

    // Fingers are managed by the finger routes, so an edit must not change them
    // (the panel may hold an outdated list).
    let mut edited = (*user).clone();
    edited.finger_ids = stored.finger_ids;

    if write_user(&edited).is_err() {
        return Status::InternalServerError;
    }

    log(format!("Edited user: {id}"), get_doer(cookies));
    sync::notify_doors(format!("user {id} edited"));
    Status::Ok
}

// ---------------------------------------------------------------------------
// Fingerprints
//
// A user can have several fingers. Every finger has an ID that is unique across
// all users; the template is stored as `Database/Fingerprints/<finger_id>.bin`
// and the ID is listed in the owning user's `fingerIds`.
//
// Enrolling a finger:
//   1. The panel asks `GET /next-finger-id` for a free finger ID.
//   2. The panel calls the door: `GET /enroll-start/<user_id>/<finger_id>`.
//   3. The door POSTs the template to `/enroll-finished/<user_id>/<finger_id>`
//      (or reports a problem to `/enroll-error/<user_id>/<finger_id>`).
// ---------------------------------------------------------------------------

// The lowest finger ID that no user has yet.
#[get("/next-finger-id")]
fn next_finger_id(cookies: &CookieJar<'_>) -> Result<Json<u32>, Status> {
    check_session(cookies)?;
    Ok(Json(lowest_free_finger_id()))
}

// The controller uploads the captured fingerprint template here.
#[post("/enroll-finished/<user_id>/<finger_id>", data = "<fingerprint_file>")]
async fn enroll_finished(
    mut fingerprint_file: TempFile<'_>,
    user_id: u32,
    finger_id: u32,
) -> Status {
    if finger_id == 0 {
        return Status::BadRequest;
    }

    let Some(mut user) = read_user(user_id) else {
        return Status::NotFound;
    };

    // A finger ID may only belong to one user.
    if read_all_users()
        .iter()
        .any(|other| other.id != user_id && other.finger_ids.contains(&finger_id))
    {
        return Status::Conflict;
    }

    if fs::create_dir_all(fingerprints_directory()).is_err() {
        return Status::InternalServerError;
    }

    // Enrolling an existing finger ID again replaces its template.
    if fingerprint_file.copy_to(finger_path(finger_id)).await.is_err() {
        return Status::InternalServerError;
    }

    if !user.finger_ids.contains(&finger_id) {
        user.finger_ids.push(finger_id);
        user.finger_ids.sort();

        if write_user(&user).is_err() {
            return Status::InternalServerError;
        }
    }

    log(
        format!("Fingerprint {finger_id} enrolled for user: {user_id}"),
        "Door controller".to_string(),
    );
    sync::notify_doors(format!("fingerprint {finger_id} of user {user_id} enrolled"));
    Status::Ok
}

// The controller reports a failed enrollment here.
#[post("/enroll-error/<user_id>/<finger_id>", data = "<message>")]
fn enroll_error(user_id: u32, finger_id: u32, message: String) -> Status {
    log(
        format!(
            "Fingerprint {finger_id} enrollment failed for user {user_id}: {}",
            message.trim()
        ),
        "Door controller".to_string(),
    );
    Status::Ok
}

#[delete("/delete-finger/<user_id>/<finger_id>")]
fn delete_finger(user_id: u32, finger_id: u32, cookies: &CookieJar<'_>) -> Status {
    if let Err(status) = check_session(cookies) {
        return status;
    }

    let Some(mut user) = read_user(user_id) else {
        return Status::NotFound;
    };

    if !user.finger_ids.contains(&finger_id) {
        return Status::NotFound;
    }

    user.finger_ids.retain(|id| *id != finger_id);

    if write_user(&user).is_err() {
        return Status::InternalServerError;
    }

    let _ = fs::remove_file(finger_path(finger_id));

    log(
        format!("Deleted fingerprint {finger_id} of user: {user_id}"),
        get_doer(cookies),
    );
    sync::notify_doors(format!("fingerprint {finger_id} of user {user_id} deleted"));
    Status::Ok
}

fn fingerprints_directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("Database")
        .join("Fingerprints")
}

pub fn finger_path(finger_id: u32) -> PathBuf {
    fingerprints_directory().join(format!("{finger_id}.bin"))
}

fn read_user(id: u32) -> Option<User> {
    let content = fs::read_to_string(users_directory().join(format!("{id}.json"))).ok()?;
    serde_json::from_str(&content).ok()
}

fn write_user(user: &User) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(user).map_err(std::io::Error::other)?;
    fs::write(users_directory().join(format!("{}.json", user.id)), json)
}

pub fn read_all_users() -> Vec<User> {
    fs::read_dir(users_directory())
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|x| x.to_str()) == Some("json"))
        .filter_map(|path| fs::read_to_string(path).ok())
        .filter_map(|content| serde_json::from_str::<User>(&content).ok())
        .collect()
}

fn lowest_free_finger_id() -> u32 {
    let used: std::collections::HashSet<u32> = read_all_users()
        .into_iter()
        .flat_map(|user| user.finger_ids)
        .collect();

    (1..).find(|id| !used.contains(id)).unwrap_or(u32::MAX)
}

fn users_directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("Database")
        .join("Users")
}

pub fn check_session(cookies: &CookieJar<'_>) -> Result<(), Status> {
    match cookies.get_private("session") {
        Some(cookie) if cookie.value() == "valid_session_cookie" => Ok(()),
        _ => Err(Status::Unauthorized),
    }
}

pub fn get_doer(cookies: &CookieJar<'_>) -> String {
    cookies
        .get_private("doer")
        .map(|cookie| cookie.value().to_string())
        .unwrap_or_else(|| "Unknown".to_string())
}

// Configuration changes go to Conf.log.
pub fn log(event: String, doer: String) {
    logs::write_log(logs::LogKind::Conf, &event, &doer);
}

// Login attempts and door events go to Auth.log.
fn log_auth(event: String, doer: String) {
    logs::write_log(logs::LogKind::Auth, &event, &doer);
}

fn get_panel_users_file_names() -> Vec<PathBuf> {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("PanelUsers");

    match fs::read_dir(directory) {
        Ok(entries) => entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|x| x.to_str()) == Some("json"))
            .filter_map(|path| path.file_name().map(PathBuf::from))
            .collect(),
        Err(_) => Vec::new(),
    }
}

#[launch]
fn rocket() -> _ {
    // Creates the door secret on first start so it can be copied to the doors.
    sync::door_secret();

    let cors = CorsOptions {
        allowed_origins: AllowedOrigins::all(),
        allowed_headers: AllowedHeaders::all(),
        allow_credentials: true,
        ..Default::default()
    }
    .to_cors()
    .expect("CORS configuration failed");

    rocket::build()
        .attach(cors)
        .mount(
            "/",
            routes![
                get_auth_state,
                verify_login,
                users_data,
                add_user,
                delete_user,
                edit_user,
                doors::doors_data,
                doors::add_door_route,
                doors::delete_door_route,
                enroll_finished,
                enroll_error,
                next_finger_id,
                delete_finger,
                logs::get_logs,
                logs::clear_logs,
                sync::update_doors,
                sync::update_finished,
                sync::update_error,
                sync::get_revision,
                sync::get_manifest,
                sync::get_fingerprint,
                sync::get_sync_state,
            ],
        )
}
