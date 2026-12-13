//! The bundled static files: scripts, styles and fonts.

use super::*;

pub(super) async fn htmx_js() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/javascript"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        include_bytes!("../../static/htmx.min.js").as_slice(),
    )
}

pub(super) async fn style_css() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/css"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        include_str!("../../static/style.css"),
    )
}

pub(super) async fn meno_js() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/javascript"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        include_str!("../../static/meno.js"),
    )
}

// KaTeX is vendored so the page typesets math without any outside request.
pub(super) async fn katex_js() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/javascript"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        include_bytes!("../../static/katex/katex.min.js").as_slice(),
    )
}

pub(super) async fn katex_css() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/css"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        include_str!("../../static/katex/katex.min.css"),
    )
}

pub(super) async fn katex_font(Path(file): Path<String>) -> Response {
    let bytes: &'static [u8] = match file.as_str() {
        "KaTeX_AMS-Regular.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_AMS-Regular.woff2").as_slice()
        }
        "KaTeX_Caligraphic-Bold.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_Caligraphic-Bold.woff2").as_slice()
        }
        "KaTeX_Caligraphic-Regular.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_Caligraphic-Regular.woff2").as_slice()
        }
        "KaTeX_Fraktur-Bold.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_Fraktur-Bold.woff2").as_slice()
        }
        "KaTeX_Fraktur-Regular.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_Fraktur-Regular.woff2").as_slice()
        }
        "KaTeX_Main-Bold.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_Main-Bold.woff2").as_slice()
        }
        "KaTeX_Main-BoldItalic.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_Main-BoldItalic.woff2").as_slice()
        }
        "KaTeX_Main-Italic.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_Main-Italic.woff2").as_slice()
        }
        "KaTeX_Main-Regular.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_Main-Regular.woff2").as_slice()
        }
        "KaTeX_Math-BoldItalic.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_Math-BoldItalic.woff2").as_slice()
        }
        "KaTeX_Math-Italic.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_Math-Italic.woff2").as_slice()
        }
        "KaTeX_SansSerif-Bold.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_SansSerif-Bold.woff2").as_slice()
        }
        "KaTeX_SansSerif-Italic.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_SansSerif-Italic.woff2").as_slice()
        }
        "KaTeX_SansSerif-Regular.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_SansSerif-Regular.woff2").as_slice()
        }
        "KaTeX_Script-Regular.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_Script-Regular.woff2").as_slice()
        }
        "KaTeX_Size1-Regular.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_Size1-Regular.woff2").as_slice()
        }
        "KaTeX_Size2-Regular.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_Size2-Regular.woff2").as_slice()
        }
        "KaTeX_Size3-Regular.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_Size3-Regular.woff2").as_slice()
        }
        "KaTeX_Size4-Regular.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_Size4-Regular.woff2").as_slice()
        }
        "KaTeX_Typewriter-Regular.woff2" => {
            include_bytes!("../../static/katex/fonts/KaTeX_Typewriter-Regular.woff2").as_slice()
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    (
        [
            (header::CONTENT_TYPE, "font/woff2"),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        bytes,
    )
        .into_response()
}
