use gloo_net::http::Request;
use serde::Deserialize;
use wasm_bindgen_futures::spawn_local;
use web_sys::window;
use yew::prelude::*;

use super::notice::{error, success, NoticeSender};
use crate::config::api;

#[derive(Deserialize, Clone, PartialEq)]
pub struct LogEntry {
    pub time: String,
    pub doer: String,
    pub event: String,
}

pub async fn fetch_logs(kind: &str, limit: usize) -> Option<Vec<LogEntry>> {
    let response = Request::get(&api(&format!("/logs/{kind}?limit={limit}")))
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
        .ok()?;

    if !response.ok() {
        return None;
    }

    response.json::<Vec<LogEntry>>().await.ok()
}

#[function_component(LogPage)]
pub fn log_page() -> Html {
    let notify = use_context::<NoticeSender>().expect("NoticeSender context not found");
    let kind = use_state(|| "conf".to_string());
    let entries = use_state(Vec::<LogEntry>::new);
    let filter = use_state(String::new);

    let reload = {
        let entries = entries.clone();
        let notify = notify.clone();
        Callback::from(move |kind: String| {
            let entries = entries.clone();
            let notify = notify.clone();
            spawn_local(async move {
                match fetch_logs(&kind, 500).await {
                    Some(data) => entries.set(data),
                    None => notify.emit(error("Could not load the log.")),
                }
            });
        })
    };

    {
        let reload = reload.clone();
        use_effect_with((*kind).clone(), move |kind| {
            reload.emit(kind.clone());
            || ()
        });
    }

    let select_kind = |name: &'static str| {
        let kind = kind.clone();
        Callback::from(move |_| kind.set(name.to_string()))
    };

    let clear = {
        let kind = kind.clone();
        let reload = reload.clone();
        let notify = notify.clone();
        Callback::from(move |_| {
            let confirmed = window()
                .and_then(|w| w.confirm_with_message("Clear this log permanently?").ok())
                .unwrap_or(false);
            if !confirmed {
                return;
            }

            let kind = (*kind).clone();
            let reload = reload.clone();
            let notify = notify.clone();
            spawn_local(async move {
                let result = Request::delete(&api(&format!("/logs/{kind}")))
                    .credentials(web_sys::RequestCredentials::Include)
                    .send()
                    .await;

                match result {
                    Ok(r) if r.ok() => notify.emit(success("Log cleared.")),
                    _ => notify.emit(error("Could not clear the log.")),
                }
                reload.emit(kind);
            });
        })
    };

    let on_filter = {
        let filter = filter.clone();
        Callback::from(move |e: InputEvent| {
            use yew::TargetCast;
            if let Some(input) = e.target_dyn_into::<web_sys::HtmlInputElement>() {
                filter.set(input.value());
            }
        })
    };

    let needle = filter.to_lowercase();
    let visible = entries.iter().filter(|entry| {
        needle.is_empty()
            || entry.doer.to_lowercase().contains(&needle)
            || entry.event.to_lowercase().contains(&needle)
            || entry.time.contains(&needle)
    });

    html! {
        <>
            <h1>{"Logs"}</h1>
            <div>
                <button onclick={select_kind("conf")} disabled={*kind == "conf"}>{"Configuration"}</button>
                <button onclick={select_kind("auth")} disabled={*kind == "auth"}>{"Access"}</button>
                <button onclick={let reload = reload.clone(); let kind = kind.clone(); Callback::from(move |_| reload.emit((*kind).clone()))}>{"Refresh"}</button>
                <button onclick={clear}>{"Clear log"}</button>
                <input type="text" placeholder="Search" value={(*filter).clone()} oninput={on_filter}/>
            </div>
            <table>
                <thead><tr><th>{"Time"}</th><th>{"Who"}</th><th>{"Event"}</th></tr></thead>
                <tbody>
                    { for visible.map(|entry| html! {
                        <tr>
                            <td>{ &entry.time }</td>
                            <td>{ &entry.doer }</td>
                            <td>{ &entry.event }</td>
                        </tr>
                    }) }
                </tbody>
            </table>
            if entries.is_empty() {
                <p>{"No entries."}</p>
            }
        </>
    }
}
