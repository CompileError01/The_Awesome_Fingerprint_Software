use yew::platform::spawn_local;
use yew::prelude::*;

mod components;
mod config;
use config::api;
use components::notice::{Notice, NoticeSender};
use gloo::timers::callback::Timeout;
use components::login_page::LoginPage;
use components::dashboard_page::DashboardPage;
use components::doors_page::DoorsPage;
use components::log_page::LogPage;
use components::users_page::UsersPage;

use reqwest::StatusCode;

use gloo_net::http::Request;
use web_sys::RequestCredentials;

#[derive(Clone, PartialEq)]
enum Pages {
    DashboardPage,
    UsersPage,
    DoorsPage,
    LogPage,
}

#[derive(PartialEq)]
pub enum AuthState {
    LoggedOut,
    LoggedIn,
    
}



#[component]
fn App() -> Html {
    let auth_state = use_state(|| AuthState::LoggedOut);
    let notice = use_state(|| Option::<Notice>::None);
    let notice_timeout = use_mut_ref(|| Option::<Timeout>::None);

    let notify: NoticeSender = {
        let notice = notice.clone();
        let notice_timeout = notice_timeout.clone();
        Callback::from(move |new_notice: Notice| {
            notice.set(Some(new_notice));
            let notice = notice.clone();
            *notice_timeout.borrow_mut() =
                Some(Timeout::new(6000, move || notice.set(None)));
        })
    };

    let value = auth_state.clone();
    use_effect_with((), move |_| {
            spawn_local(async move {
                let mut backend_auth_state: u16 = 401;

                let backend_auth_state = get_auth_state().await; 
        
                if backend_auth_state == 200 {
                    value.set(AuthState::LoggedIn);
                }
            });
    
            || ()
        });
    
    let current_page = use_state(|| Pages::DashboardPage);

    let dashboard_page = {
        let current_page = current_page.clone();
        Callback::from(move |_: MouseEvent| current_page.set(Pages::DashboardPage))
    };
    let users_page = {
        let current_page = current_page.clone();
        Callback::from(move |_: MouseEvent| current_page.set(Pages::UsersPage))
    };
    let doors_page = {
        let current_page = current_page.clone();
        Callback::from(move |_: MouseEvent| current_page.set(Pages::DoorsPage))
    };
    let log_page = {
        let current_page = current_page.clone();
        Callback::from(move |_: MouseEvent| current_page.set(Pages::LogPage))
    };
    
    let notice_handle_for_click = notice.clone();

    html! {
        <ContextProvider<UseStateHandle<AuthState>> context={auth_state.clone()}>
        <ContextProvider<NoticeSender> context={notify}>
        <>
        if let Some(notice) = &*notice {
            <div
                class={if notice.ok { "notice notice-ok" } else { "notice notice-error" }}
                role="status"
                onclick={{
                    let notice = notice_handle_for_click.clone();
                    Callback::from(move |_| notice.set(None))
                }}
            >
                { &notice.text }
            </div>
        }
        <hr/>
        {
            match *auth_state {
                AuthState::LoggedOut => html! { <LoginPage/> },
                AuthState::LoggedIn => html! {
                    <>
                    <div>
                        <button onclick={dashboard_page}>{ "Dashboard" }</button>
                        <button onclick={users_page}>{ "Users" }</button>
                        <button onclick={doors_page}>{ "Doors" }</button>
                        <button onclick={log_page}>{ "Logs" }</button>
                    </div>
                    
                    <hr/>
                    {
                        match *current_page {
                            Pages::DashboardPage => html! { <DashboardPage/> },
                            Pages::UsersPage => html! { <UsersPage/> },
                            Pages::DoorsPage => html! { <DoorsPage/> },
                            Pages::LogPage => html! { <LogPage/> },
                        }
                    }
                    </>
                    
                }
            }
        }
    
        </>
        </ContextProvider<NoticeSender>>
        </ContextProvider<UseStateHandle<AuthState>>>
    }
}

fn main() {
    yew::Renderer::<App>::new().render();
}

async fn get_auth_state() -> u16 {
    match Request::get(&api("/get-auth-state"))
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
    {
        Ok(response) => response.status(),
        Err(_) => 0,
    }
}
