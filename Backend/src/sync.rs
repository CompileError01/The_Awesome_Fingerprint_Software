// Synchronisation between the main Pi (this server) and the door Pis.
//
// See `Documentation/Synchronisation.md` for the full description. In short:
//   - every change bumps a REVISION number,
//   - the server tells the doors ("push", best effort),
//   - the doors fetch a manifest + the fingerprint templates they miss ("pull"),
//   - the doors report which revision they now have.
// All routes the doors use need the shared secret as `Authorization: Bearer <secret>`.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use rocket::http::{CookieJar, Status};
use rocket::request::{FromRequest, Outcome, Request};
use rocket::serde::json::Json;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::doors::{load_doors, Door};
use crate::{DoorAccess, User};

// Port the door controllers listen on.
const DOOR_PORT: u16 = 8000;

// Serialises every read-modify-write of the files below.
static STATE_LOCK: Mutex<()> = Mutex::new(());

// ---------------------------------------------------------------------------
// Shared secret
// ---------------------------------------------------------------------------

fn secret_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("door_secret.txt")
}

// Order: environment variable TAFS_DOOR_SECRET, then Backend/door_secret.txt.
// If neither exists a random secret is created and written to the file.
pub fn door_secret() -> &'static str {
    static SECRET: OnceLock<String> = OnceLock::new();

    SECRET.get_or_init(|| {
        if let Ok(secret) = std::env::var("TAFS_DOOR_SECRET") {
            if !secret.trim().is_empty() {
                return secret.trim().to_string();
            }
        }

        if let Ok(secret) = fs::read_to_string(secret_path()) {
            if !secret.trim().is_empty() {
                return secret.trim().to_string();
            }
        }

        let secret = format!("{:032x}{:032x}", rand::random::<u128>(), rand::random::<u128>());

        if fs::write(secret_path(), &secret).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(secret_path(), fs::Permissions::from_mode(0o600));
            }
            println!("Created a new door secret in {}", secret_path().display());
        }

        secret
    })
}

// Compares without stopping at the first difference.
fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// Request guard: the request must carry the door secret.
pub struct DoorAuth;

#[rocket::async_trait]
impl<'r> FromRequest<'r> for DoorAuth {
    type Error = ();

    async fn from_request(request: &'r Request<'_>) -> Outcome<Self, Self::Error> {
        let token = request
            .headers()
            .get_one("Authorization")
            .and_then(|value| value.strip_prefix("Bearer "));

        match token {
            Some(token) if same_secret(token, door_secret()) => Outcome::Success(DoorAuth),
            _ => Outcome::Error((Status::Unauthorized, ())),
        }
    }
}

// ---------------------------------------------------------------------------
// Revision and per-door state (both live in Database/Sync/)
// ---------------------------------------------------------------------------

fn sync_directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("Database")
        .join("Sync")
}

fn read_revision() -> u64 {
    fs::read_to_string(sync_directory().join("revision.txt"))
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0)
}

// Called for every change. Returns the new revision.
fn bump_revision() -> u64 {
    let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let revision = read_revision() + 1;

    let _ = fs::create_dir_all(sync_directory());
    let _ = fs::write(sync_directory().join("revision.txt"), revision.to_string());
    revision
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct DoorSyncState {
    // The revision the door last reported as applied (0 = never).
    revision: u64,
    // Result of the door's last report.
    ok: bool,
    message: String,
    time: String,
}

fn read_states() -> HashMap<u32, DoorSyncState> {
    fs::read_to_string(sync_directory().join("state.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn record_state(door_id: u32, revision: u64, ok: bool, message: String) {
    let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut states = read_states();

    let previous_revision = states.get(&door_id).map(|state| state.revision).unwrap_or(0);

    states.insert(
        door_id,
        DoorSyncState {
            // A failed update keeps the revision the door still runs on.
            revision: if ok { revision } else { previous_revision },
            ok,
            message,
            time: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        },
    );

    let _ = fs::create_dir_all(sync_directory());
    if let Ok(json) = serde_json::to_string_pretty(&states) {
        let _ = fs::write(sync_directory().join("state.json"), json);
    }
}

// ---------------------------------------------------------------------------
// Server -> door: "please update"
// ---------------------------------------------------------------------------

async fn ask_door_to_update(door: &Door) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|error| error.to_string())?;

    let url = format!("https://{}:{}/get-update/{}", door.ip_addr, DOOR_PORT, door.id);
    let response = client
        .get(url)
        .bearer_auth(door_secret())
        .send()
        .await
        .map_err(|error| error.to_string())?;

    if response.status().is_success() {
        Ok(())
    } else {
        Err(format!("door answered HTTP {}", response.status()))
    }
}

// Call this after every change to users, fingerprints or doors. It raises the
// revision and tells the doors in the background, so the request that caused the
// change does not wait for slow or offline doors.
pub fn notify_doors(reason: String) {
    let revision = bump_revision();

    rocket::tokio::spawn(async move {
        for door in load_doors() {
            match ask_door_to_update(&door).await {
                Ok(()) => crate::log(
                    format!("Asked door {} ({}) to update to revision {revision}: {reason}", door.id, door.name),
                    "Server".to_string(),
                ),
                // An offline door keeps working with its old data and catches up
                // when it polls the revision (see the documentation).
                Err(error) => crate::log(
                    format!("Could not reach door {} ({}) for update: {error}", door.id, door.name),
                    "Server".to_string(),
                ),
            }
        }
    });
}

// Manual trigger from the panel.
#[post("/update-doors")]
pub fn update_doors(cookies: &CookieJar<'_>) -> Status {
    if let Err(status) = crate::check_session(cookies) {
        return status;
    }

    notify_doors(format!("requested by {}", crate::get_doer(cookies)));
    Status::Ok
}

// ---------------------------------------------------------------------------
// Door -> server: result of an update
// ---------------------------------------------------------------------------

// The door applied the data of `revision`.
#[post("/update-finished/<door_id>/<revision>")]
pub fn update_finished(_auth: DoorAuth, door_id: u32, revision: u64) -> Status {
    if !load_doors().iter().any(|door| door.id == door_id) {
        return Status::NotFound;
    }

    record_state(door_id, revision, true, "ok".to_string());
    crate::log(
        format!("Door {door_id} finished updating to revision {revision}"),
        "Door controller".to_string(),
    );
    Status::Ok
}

// The door could not update; the body is the error text. It keeps its old data.
#[post("/update-error/<door_id>", data = "<message>")]
pub fn update_error(_auth: DoorAuth, door_id: u32, message: String) -> Status {
    if !load_doors().iter().any(|door| door.id == door_id) {
        return Status::NotFound;
    }

    record_state(door_id, 0, false, message.trim().to_string());
    crate::log(
        format!("Door {door_id} failed to update: {}", message.trim()),
        "Door controller".to_string(),
    );
    Status::Ok
}

// ---------------------------------------------------------------------------
// Door -> server: fetching the data
// ---------------------------------------------------------------------------

// Cheap check the doors poll to see whether they are behind.
#[get("/sync/revision")]
pub fn get_revision(_auth: DoorAuth) -> Json<u64> {
    Json(read_revision())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestUser {
    id: u32,
    is_group_leader: bool,
    expires_on: Option<String>,
    open_duration: u32,
    // Only the entry for the requesting door.
    access: DoorAccess,
    finger_ids: Vec<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestFinger {
    id: u32,
    user_id: u32,
    sha256: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    revision: u64,
    door_id: u32,
    users: Vec<ManifestUser>,
    fingers: Vec<ManifestFinger>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

// Everything the given door needs: the users that may open it and their fingers.
#[get("/sync/manifest/<door_id>")]
pub fn get_manifest(_auth: DoorAuth, door_id: u32) -> Result<Json<Manifest>, Status> {
    if !load_doors().iter().any(|door| door.id == door_id) {
        return Err(Status::NotFound);
    }

    // Read the revision first: if something changes while we read the rest the
    // door only ends up one revision behind and is notified again.
    let revision = read_revision();

    let mut users = Vec::new();
    let mut fingers = Vec::new();

    for user in crate::read_all_users() {
        let User {
            id,
            is_group_leader,
            expires_on,
            open_duration,
            door_access,
            finger_ids,
            ..
        } = user;

        let Some(access) = door_access.into_iter().find(|access| access.door_id == door_id) else {
            continue;
        };

        // Only fingers whose template file exists can be synchronised.
        let mut usable_fingers = Vec::new();
        for finger_id in finger_ids {
            if let Ok(bytes) = fs::read(crate::finger_path(finger_id)) {
                usable_fingers.push(finger_id);
                fingers.push(ManifestFinger {
                    id: finger_id,
                    user_id: id,
                    sha256: sha256_hex(&bytes),
                });
            }
        }

        users.push(ManifestUser {
            id,
            is_group_leader,
            expires_on,
            open_duration,
            access,
            finger_ids: usable_fingers,
        });
    }

    users.sort_by_key(|user| user.id);
    fingers.sort_by_key(|finger| finger.id);

    Ok(Json(Manifest { revision, door_id, users, fingers }))
}

// One fingerprint template (raw bytes).
#[get("/sync/fingerprint/<finger_id>")]
pub fn get_fingerprint(_auth: DoorAuth, finger_id: u32) -> Result<Vec<u8>, Status> {
    let mut bytes = Vec::new();

    fs::File::open(crate::finger_path(finger_id))
        .and_then(|mut file| file.read_to_end(&mut bytes))
        .map_err(|_| Status::NotFound)?;

    Ok(bytes)
}

// ---------------------------------------------------------------------------
// Panel: how up to date are the doors?
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DoorSyncInfo {
    door_id: u32,
    // None = the door never reported anything.
    state: Option<DoorSyncState>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncOverview {
    revision: u64,
    doors: Vec<DoorSyncInfo>,
}

#[get("/sync/state")]
pub fn get_sync_state(cookies: &CookieJar<'_>) -> Result<Json<SyncOverview>, Status> {
    crate::check_session(cookies)?;

    let mut states = read_states();

    Ok(Json(SyncOverview {
        revision: read_revision(),
        doors: load_doors()
            .into_iter()
            .map(|door| DoorSyncInfo {
                door_id: door.id,
                state: states.remove(&door.id),
            })
            .collect(),
    }))
}
