use gloo_net::http::Request;
use serde::Deserialize;
use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;

use super::log_page::{fetch_logs, LogEntry};
use crate::config::api;

#[derive(Deserialize, Clone, PartialEq)]
struct DoorSummary {
    id: u32,
    name: String,
    status: String,
    ip_addr: String,
}

#[derive(Deserialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct DoorSyncState {
    revision: u64,
    ok: bool,
    message: String,
    time: String,
}

#[derive(Deserialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct DoorSyncInfo {
    door_id: u32,
    state: Option<DoorSyncState>,
}

#[derive(Deserialize, Clone, PartialEq, Default)]
struct SyncOverview {
    revision: u64,
    doors: Vec<DoorSyncInfo>,
}

// Text for the "Data" column of a door.
fn sync_text(info: Option<&DoorSyncInfo>, current: u64) -> String {
    match info.and_then(|info| info.state.as_ref()) {
        None => "Never synchronised".to_string(),
        Some(state) if !state.ok => format!("Last update failed: {} ({})", state.message, state.time),
        Some(state) if state.revision >= current => format!("Up to date (revision {})", state.revision),
        Some(state) => format!("Behind (revision {} of {current})", state.revision),
    }
}

#[function_component(DashboardPage)]
pub fn dashboard_page() -> Html {
    let doors = use_state(Vec::<DoorSummary>::new);
    let events = use_state(Vec::<LogEntry>::new);
    let sync = use_state(SyncOverview::default);

    {
        let doors = doors.clone();
        let events = events.clone();
        let sync = sync.clone();
        use_effect_with((), move |_| {
            spawn_local(async move {
                let response = Request::get(&api("/doors-data"))
                    .credentials(web_sys::RequestCredentials::Include)
                    .send()
                    .await;
                if let Ok(response) = response {
                    if let Ok(data) = response.json::<Vec<DoorSummary>>().await {
                        doors.set(data);
                    }
                }
                if let Ok(response) = Request::get(&api("/sync/state"))
                    .credentials(web_sys::RequestCredentials::Include)
                    .send()
                    .await
                {
                    if let Ok(data) = response.json::<SyncOverview>().await {
                        sync.set(data);
                    }
                }
                if let Some(data) = fetch_logs("auth", 10).await {
                    events.set(data);
                }
            });
            || ()
        });
    }

    html! {
        <>
            <h1>{"Dashboard"}</h1>
            <h2>{"Doors"}</h2>
            <table>
                <thead><tr><th>{"ID"}</th><th>{"Name"}</th><th>{"Status"}</th><th>{"IP"}</th><th>{"Data"}</th></tr></thead>
                <tbody>
                    { for doors.iter().map(|door| html! {
                        <tr>
                            <td>{ door.id }</td>
                            <td>{ &door.name }</td>
                            <td>{ &door.status }</td>
                            <td>{ &door.ip_addr }</td>
                            <td>{ sync_text(sync.doors.iter().find(|info| info.door_id == door.id), sync.revision) }</td>
                        </tr>
                    }) }
                </tbody>
            </table>
            <h2>{"Recent events"}</h2>
            <table>
                <thead><tr><th>{"Time"}</th><th>{"Who"}</th><th>{"Event"}</th></tr></thead>
                <tbody>
                    { for events.iter().map(|entry| html! {
                        <tr>
                            <td>{ &entry.time }</td>
                            <td>{ &entry.doer }</td>
                            <td>{ &entry.event }</td>
                        </tr>
                    }) }
                </tbody>
            </table>
        </>
    }
}
