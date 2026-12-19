use yew::prelude::*;

#[derive(Clone, PartialEq)]
pub struct Notice {
    pub ok: bool,
    pub text: String,
}

// Components get this through `use_context::<NoticeSender>()`.
pub type NoticeSender = Callback<Notice>;

pub fn success(text: impl Into<String>) -> Notice {
    Notice { ok: true, text: text.into() }
}

pub fn error(text: impl Into<String>) -> Notice {
    Notice { ok: false, text: text.into() }
}
