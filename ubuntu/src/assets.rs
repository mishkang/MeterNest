use std::borrow::Cow;
use wry::http::{Method, Request, Response, StatusCode};

pub const SCHEME: &str = "meternest";
pub const ORIGIN: &str = "meternest://localhost";

const SETTINGS: &str = include_str!("../../ui/settings/index.html");
const SETTINGS_STYLE: &str = include_str!("../../ui/settings/style.css");
const UBUNTU_STYLE: &str = include_str!("../settings.css");

pub fn serve(request: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let asset = if request.method() != Method::GET {
        None
    } else {
        match request.uri().path() {
            "/settings/index.html" => Some((
                "text/html; charset=utf-8",
                Cow::Owned(
                    SETTINGS
                        .replace(
                            "<body data-view=\"settings\">",
                            "<body data-view=\"settings\" class=\"ubuntu\">",
                        )
                        .into_bytes(),
                ),
            )),
            "/settings/style.css" => Some((
                "text/css; charset=utf-8",
                Cow::Owned(format!("{SETTINGS_STYLE}\n{UBUNTU_STYLE}").into_bytes()),
            )),
            "/codex-monitor/panel.html" => Some((
                "text/html; charset=utf-8",
                Cow::Owned(
                    include_str!("../../ui/codex-monitor/panel.html")
                        .replace("class=\"provider-tabs\"", "class=\"provider-tabs\" hidden")
                        .into_bytes(),
                ),
            )),
            "/codex-monitor/panel.css" => Some((
                "text/css; charset=utf-8",
                bytes(include_bytes!("../../ui/codex-monitor/panel.css")),
            )),
            "/runtime/bootstrap.js" => Some((
                "text/javascript; charset=utf-8",
                bytes(include_bytes!("../../ui/runtime/bootstrap.js")),
            )),
            "/runtime/meternest_ui.js" => Some((
                "text/javascript; charset=utf-8",
                bytes(include_bytes!("../runtime/meternest_ui.js")),
            )),
            "/runtime/meternest_ui_bg.wasm" => Some((
                "application/wasm",
                bytes(include_bytes!("../runtime/meternest_ui_bg.wasm")),
            )),
            _ => None,
        }
    };
    let (status, mime, body) = match asset {
        Some((mime, bytes)) => (StatusCode::OK, mime, bytes),
        None => (StatusCode::NOT_FOUND, "text/plain", bytes(b"")),
    };
    Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("X-Content-Type-Options", "nosniff")
        .body(body)
        .unwrap()
}

fn bytes(bytes: &'static [u8]) -> Cow<'static, [u8]> {
    Cow::Borrowed(bytes)
}
