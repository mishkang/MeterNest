use std::borrow::Cow;
use wry::http::{Request, Response, StatusCode};

pub const SCHEME: &str = "meternest";
#[cfg(target_os = "windows")]
pub const ORIGIN: &str = "http://meternest.localhost";
#[cfg(target_os = "macos")]
pub const ORIGIN: &str = "meternest://localhost";

macro_rules! files {
    ($(($path:literal, $mime:literal)),* $(,)?) => {
        fn get(path: &str) -> Option<(&'static str, &'static [u8])> {
            match path {
                $($path => Some(($mime, include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"), "/../ui", $path
                )))),)*
                _ => None,
            }
        }
    };
}

files! {
    ("/codex-monitor/panel.html", "text/html; charset=utf-8"),
    ("/codex-monitor/panel.css", "text/css; charset=utf-8"),
    ("/codex-monitor/hover.html", "text/html; charset=utf-8"),
    ("/codex-monitor/hover.css", "text/css; charset=utf-8"),
    ("/settings/index.html", "text/html; charset=utf-8"),
    ("/settings/style.css", "text/css; charset=utf-8"),
    ("/runtime/bootstrap.js", "text/javascript; charset=utf-8"),
    ("/runtime/meternest_ui.js", "text/javascript; charset=utf-8"),
    ("/runtime/meternest_ui_bg.wasm", "application/wasm"),
}

pub fn serve(request: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let data = (request.method() == wry::http::Method::GET)
        .then(|| get(request.uri().path()))
        .flatten();
    match data {
        Some((mime, bytes)) => Response::builder()
            .header("Content-Type", mime)
            .header("X-Content-Type-Options", "nosniff")
            .body(Cow::Borrowed(bytes))
            .unwrap(),
        None => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Cow::Borrowed(&[][..]))
            .unwrap(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_assets_are_served() {
        for path in [
            "/private",
            "/settings/../Cargo.toml",
            "/runtime/%2e%2e/Cargo.lock",
        ] {
            assert_eq!(
                serve(&Request::get(path).body(vec![]).unwrap()).status(),
                StatusCode::NOT_FOUND
            );
        }
        let wasm = serve(
            &Request::get("/runtime/meternest_ui_bg.wasm")
                .body(vec![])
                .unwrap(),
        );
        assert_eq!(wasm.headers()["content-type"], "application/wasm");
        assert!(wasm.body().starts_with(b"\0asm"));
    }
}
