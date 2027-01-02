use percent_encoding::percent_decode_str;

use super::Revisions;
use crate::CliError;
use crate::renderer::{PreviewBundle, PreviewRequest};

pub(super) fn fixture_locale(path: &str) -> Option<&'static str> {
    match path {
        "/gardens" | "/archive" => Some("en"),
        "/de" | "/de/gardens" | "/de/archive" => Some("de"),
        "/ar" | "/ar/gardens" | "/ar/archive" => Some("ar"),
        _ => None,
    }
}

pub(super) fn selection(defaults: &PreviewRequest, query: &str) -> Option<PreviewRequest> {
    let mut request = defaults.clone();
    let mut seen_scenario = false;
    for field in query.split('&') {
        let (key, value) = field.split_once('=').unwrap_or((field, ""));
        // URLSearchParams decodes names and reads the first occurrence.
        match percent_decode_str(key).decode_utf8_lossy().as_ref() {
            "scenario" if seen_scenario => return None,
            "scenario" => {
                seen_scenario = true;
                request.scenario = value.into();
            }
            "locale" => request.locale = Some(value.into()),
            "preset" => request.preset = Some(value.into()),
            "mode" => request.mode = Some(value.into()),
            _ => {}
        }
    }
    // Share a cache entry with the stylesheets and event stream, which
    // always request the document's explicit locale.
    let locale = request.check().ok()?;
    if request.locale.is_none() {
        request.locale = Some(locale.into());
    }
    Some(request)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn layout(
    locale: &str,
    direction: &str,
    title: &str,
    styles: &str,
    body: &str,
    diagnostic: &str,
    revisions: &Revisions,
) -> String {
    let Revisions {
        instance_id,
        doc_rev,
        css_rev,
        ..
    } = revisions;
    let error_title = revisions.error_title;
    let mock_css = include_str!("platform.css");
    let script = include_str!("client.js");
    let hidden = if diagnostic.is_empty() { "hidden" } else { "" };
    format!(
        r#"<!doctype html>
<html lang="{locale}" dir="{direction}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<link rel="icon" href="/media/garden/w480">
<style>{mock_css}</style>
{styles}
</head>
<body>
{body}
<aside data-wf-dev-error role="alert" dir="ltr" {hidden}>
<h1>{error_title}</h1>
<pre>{diagnostic}</pre>
</aside>
<script data-instance-id="{instance_id}" data-doc-rev="{doc_rev}" data-css-rev="{css_rev}">{script}</script>
</body>
</html>"#
    )
}

pub(super) fn document(
    bundle: &PreviewBundle,
    request: &PreviewRequest,
    revisions: &Revisions,
) -> String {
    // All values have passed PreviewRequest::check and are URL-safe.
    let mut query = format!("?locale={}", bundle.locale);
    if let Some(key) = &request.preset {
        query.push_str("&amp;preset=");
        query.push_str(key);
    }
    if let Some(mode) = &request.mode {
        query.push_str("&amp;mode=");
        query.push_str(mode);
    }
    query.push_str("&amp;scenario=");
    query.push_str(&request.scenario);
    let styles = format!(
        r#"<link data-wf-dev-css rel="stylesheet" href="/__wf_dev/tokens.css{query}">
<link data-wf-dev-css rel="stylesheet" href="/__wf_dev/theme.css{query}">"#
    );
    layout(
        &bundle.locale,
        &bundle.direction,
        &escape(&bundle.theme_name),
        &styles,
        &bundle.html,
        "",
        revisions,
    )
}

pub(super) fn error(error: &CliError, request: &PreviewRequest, revisions: &Revisions) -> String {
    let diagnostic = serde_json::json!(error);
    let locale = request.locale.as_deref().expect("resolved preview locale");
    layout(
        locale,
        if locale == "ar" { "rtl" } else { "ltr" },
        revisions.error_title,
        "",
        "",
        &escape(&format!("{diagnostic:#}")),
        revisions,
    )
}
