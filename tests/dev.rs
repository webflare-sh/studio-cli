use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use serde_json::{Value, json};
use webflare_studio::renderer::{BundleData, BundleEntry, PreviewRequest, Renderer, RuntimeLimits};
use webflare_studio::theme::dev::{DevOptions, DevServer};

const PIXEL: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4, 0,
    0, 0, 181, 28, 12, 2, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 100, 248, 15, 0, 1, 5, 1, 1,
    39, 24, 227, 102, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

struct Theme(PathBuf);

impl Theme {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let temp = env::temp_dir();
        #[cfg(unix)]
        let temp = temp.canonicalize().unwrap();
        let theme = Self(temp.join(format!(
            "studio-dev-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
        fs::create_dir(&theme.0).unwrap();
        let bundles: Value = serde_json::from_str(include_str!(
            "../embedded/conformance/fixtures/content-v4/bundles.json"
        ))
        .unwrap();
        for (path, data) in bundles["mixed"].as_object().unwrap() {
            theme.write(path, data.as_str().unwrap().replace("garden", "orchard"));
        }
        let mut manifest: Value = serde_json::from_str(&theme.read("theme.json")).unwrap();
        manifest["name"] = json!("Orchard");
        manifest["assets"] = json!(["assets/pixel.png"]);
        manifest["settingsSchema"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "type": "select", "id": "colorMode", "label": {"en": "Mode"}, "default": "light",
                "options": [
                    {"value": "light", "label": {"en": "Light"}},
                    {"value": "dark", "label": {"en": "Dark"}}
                ]
            }));
        manifest["presets"] = json!([{
            "key": "sky", "label": {"en": "Sky"},
            "values": {"ink": "#336699", "gap": 4, "colorMode": "dark", "caption": {"de": "Hallo", "en": "Hello"}}
        }]);
        theme.write("theme.json", manifest.to_string());
        fs::create_dir(theme.0.join("assets")).unwrap();
        theme.write("assets/pixel.png", PIXEL);
        theme.write(
            "header.liquid",
            theme
                .read("header.liquid")
                .replace(
                    "<nav>",
                    r#"
          <img src="{% wf_asset 'assets/pixel.png' %}" alt="Pixel">
          <button type="button" aria-label="Menu" data-menu-toggle>Menu</button>
          <div data-menu-panel><nav>"#,
                )
                .replace("</nav>", "</nav></div>"),
        );
        theme
    }

    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.0.join(file)).unwrap()
    }

    fn write(&self, file: &str, data: impl AsRef<[u8]>) {
        fs::write(self.0.join(file), data).unwrap();
    }

    fn edit_preserving_mtime(&self, path: &str, from: &str, to: &str) {
        let file = self.0.join(path);
        let before = fs::metadata(&file).unwrap();
        let original = self.read(path);
        let updated = original.replace(from, to);
        assert_ne!(original, updated);
        assert_eq!(original.len(), updated.len());
        self.write(path, updated);
        let modified = before.modified().unwrap();
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(fs::metadata(file).unwrap().modified().unwrap(), modified);
    }

    fn serve(&self) -> Running {
        let server = self.bind();
        Running {
            addr: server.local_addr(),
            shutdown: server.shutdown_handle(),
            worker: Some(thread::spawn(move || server.run().unwrap())),
        }
    }

    fn bind(&self) -> DevServer {
        DevServer::bind(DevOptions {
            path: self.0.clone(),
            port: 0,
            ..Default::default()
        })
        .unwrap()
    }
}

impl Drop for Theme {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

struct Running {
    addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        self.worker.take().unwrap().join().unwrap();
    }
}

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        self.0.wait().unwrap();
    }
}

fn request(addr: SocketAddr, path: &str) -> BufReader<TcpStream> {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nHost: {addr}\r\n\r\n").unwrap();
    BufReader::new(stream)
}

fn line(reader: &mut BufReader<TcpStream>) -> String {
    let mut line = String::new();
    assert_ne!(reader.read_line(&mut line).unwrap(), 0, "unexpected EOF");
    line.trim_end().into()
}

#[track_caller]
fn get(addr: SocketAddr, path: &str, status: u16, mime: &str) -> Vec<u8> {
    let mut reader = request(addr, path);
    let response = line(&mut reader);
    assert!(
        response.starts_with(&format!("HTTP/1.1 {status} ")),
        "{path}: {response}"
    );
    let mut headers = Vec::new();
    loop {
        let header = line(&mut reader);
        if header.is_empty() {
            break;
        }
        headers.push(header);
    }
    assert!(
        headers
            .iter()
            .any(|h| h.starts_with(&format!("Content-Type: {mime}"))),
        "{headers:?}"
    );
    let mut body = Vec::new();
    reader.read_to_end(&mut body).unwrap();
    body
}

#[track_caller]
fn html(addr: SocketAddr, path: &str, status: u16) -> String {
    String::from_utf8(get(addr, path, status, "text/html")).unwrap()
}

fn css(addr: SocketAddr, path: &str) -> String {
    String::from_utf8(get(addr, path, 200, "text/css")).unwrap()
}

fn subscribe(addr: SocketAddr, path: &str) -> BufReader<TcpStream> {
    let mut stream = request(addr, path);
    assert_eq!(line(&mut stream), "HTTP/1.1 200 OK");
    assert_eq!(line(&mut stream), "Content-Type: text/event-stream");
    while !line(&mut stream).is_empty() {}
    stream
}

#[track_caller]
fn event(stream: &mut BufReader<TcpStream>, expected: &str) -> Value {
    let start = Instant::now();
    loop {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "timed out waiting for {expected}"
        );
        let value = line(stream);
        if value.is_empty() || value.starts_with(':') {
            continue;
        }
        assert_eq!(value, format!("event: {expected}"));
        let data = line(stream);
        return serde_json::from_str(data.strip_prefix("data: ").unwrap()).unwrap();
    }
}

#[test]
fn cli_previews_embedded_pages_and_serves_only_validated_assets_offline() {
    let theme = Theme::new();
    let mut command = Command::new(env!("CARGO_BIN_EXE_webflare-studio"));
    command.env_clear();
    // Winsock requires SystemRoot to load mswsock.dll on Windows.
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    let mut process = Process(
        command
            .current_dir(&theme.0)
            .args([
                "theme",
                "dev",
                "--json",
                "--host",
                "localhost",
                "--port",
                "0",
                "--locale",
                "de",
                "--preset",
                "sky",
                "--mode",
                "dark",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut start = String::new();
    BufReader::new(process.0.stdout.take().unwrap())
        .read_line(&mut start)
        .unwrap();
    let message: Value = serde_json::from_str(&start).unwrap();
    let url = message["data"]["url"].as_str().unwrap();
    let addr: SocketAddr = url
        .strip_prefix("http://")
        .unwrap()
        .trim_end_matches('/')
        .parse()
        .unwrap();
    assert!(addr.ip().is_loopback());
    assert_ne!(addr.port(), 0);

    let page = html(addr, "/", 200);
    for marker in [
        r#"<html lang="de" dir="ltr">"#,
        r#"data-theme="orchard""#,
        r#"data-mode="dark""#,
        "Gärten für jede Jahreszeit",
        "Hallo Offen",
        "/__wf_dev/tokens.css",
        "data-wf-dev-css",
        "/__wf_dev/theme.css",
        r#"src="/themes/dev/assets/pixel.png""#,
        "<form data-wf-form",
        "E-Mail-Adresse",
        "event.preventDefault()",
        "data-wf-consent",
        "[data-menu-toggle]",
        "[data-menu-panel]",
        "<details data-wf-language",
        "new EventSource('/__wf_dev/events",
        "events.addEventListener('css'",
        "cloneNode()",
    ] {
        assert!(page.contains(marker), "Missing {marker}");
    }
    let tokens = css(addr, "/__wf_dev/tokens.css");
    assert!(tokens.contains("--wf-primary:#336699"));
    assert!(tokens.contains("--wf-theme-gap:4rem"));
    let compiled = css(addr, "/__wf_dev/theme.css");
    assert!(compiled.contains(r#"[data-theme="orchard"]:where("#));
    assert!(compiled.contains("padding:var(--wf-theme-gap)"));
    assert_eq!(
        get(addr, "/themes/dev/assets/pixel.png", 200, "image/png"),
        PIXEL
    );
    assert_eq!(
        get(addr, "/__wf_dev/assets/pixel.png", 200, "image/png"),
        PIXEL
    );
    get(addr, "/media/garden/w960", 200, "image/svg+xml");
    for path in [
        "/themes/dev/../theme.json",
        "/__wf_dev/assets/../theme.json",
        "/themes/dev/%2e%2e/theme.json",
        "/themes/dev/header.liquid",
        "/__wf_dev/theme.json",
    ] {
        get(addr, path, 404, "text/plain");
    }
    let english = html(addr, "/?locale=en&mode=light", 200);
    assert!(english.contains("Gardens for every season"));
    assert!(english.contains("Hello Open"));
    assert!(english.contains(r#"data-mode="light""#));
    let arabic = html(addr, "/?locale=ar", 200);
    assert!(arabic.contains(r#"<html lang="ar" dir="rtl">"#));
    assert!(arabic.contains("حدائقنا"));
    assert!(html(addr, "/?preset=missing", 500).contains("unknown-preset"));
    get(addr, "/?locale=fr", 400, "text/plain");
    get(addr, "/?mode=auto", 400, "text/plain");

    let mut stream = subscribe(addr, "/__wf_dev/events");
    theme.write(
        "theme.css",
        r#"[data-theme="orchard"] main { padding: 12px }"#,
    );
    event(&mut stream, "css");
    assert!(css(addr, "/__wf_dev/theme.css?v=2").contains("padding:12px"));
}

#[test]
fn preview_accepts_utf8_bytes_and_compiles_in_manifest_order() {
    let mut bundles: Value = serde_json::from_str(include_str!(
        "../embedded/conformance/fixtures/content-v4/bundles.json"
    ))
    .unwrap();
    let files = bundles["fallback"].as_object_mut().unwrap();
    let mut manifest: Value = serde_json::from_str(files["theme.json"].as_str().unwrap()).unwrap();
    manifest["stylesheets"] = json!(["theme.css", "extra.css"]);
    files.insert("theme.json".into(), manifest.to_string().into());
    files.insert(
        "extra.css".into(),
        r#"[data-theme="garden"] footer { padding: 17px }"#.into(),
    );
    let entries: Vec<_> = files
        .iter()
        .map(|(path, source)| BundleEntry {
            path: path.clone(),
            data: BundleData::Bytes(source.as_str().unwrap().as_bytes().to_vec()),
        })
        .collect();
    let renderer = Renderer::new(RuntimeLimits::default()).unwrap();
    let bundle = renderer
        .render_preview(&entries, &PreviewRequest::default())
        .unwrap();
    assert!(bundle.html.contains(r#"data-fallback="hero""#));
    assert!(
        bundle.theme_css.find("padding:var(").unwrap()
            < bundle.theme_css.find("padding:17px").unwrap()
    );
    assert!(bundle.assets.is_empty());
}

#[test]
fn render_once_uses_the_local_manifest_and_resolves_settings_per_request() {
    let theme = Theme::new();
    let server = theme.bind();
    let bundle = server.render_once(&PreviewRequest::default()).unwrap();
    assert_eq!(bundle.theme_name, "Orchard");
    assert_eq!(bundle.theme_key, "orchard");
    assert_eq!(bundle.theme_version, "1.1.0");
    assert_eq!(bundle.locale, "en");
    assert_eq!(bundle.direction, "ltr");
    assert_eq!(bundle.mode, "light");
    assert!(bundle.token_css.contains("--wf-primary:#215346"));
    assert_eq!(bundle.assets["assets/pixel.png"], PIXEL);
}

#[test]
fn live_updates_and_diagnostics_follow_edits_until_shutdown() {
    let theme = Theme::new();
    let server = theme.bind();
    let addr = server.local_addr();
    assert_eq!(addr.ip().to_string(), "127.0.0.1");
    let shutdown = server.shutdown_handle();
    let worker = thread::spawn(move || server.run());
    let mut stream = subscribe(addr, "/__wf_dev/events");
    let mut other = subscribe(addr, "/__wf_dev/events?locale=de&preset=sky");
    let preset = html(addr, "/?locale=de&preset=sky", 200);
    assert!(preset.contains("Hallo Offen"));
    assert!(preset.contains(r#"data-mode="dark""#));
    assert!(css(addr, "/__wf_dev/tokens.css?preset=sky").contains("--wf-theme-gap:4rem"));
    assert!(!html(addr, "/", 200).contains("Hello Open"));
    let stylesheet = theme
        .read("theme.css")
        .replace("var(--wf-theme-gap)", "23px");
    theme.write("theme.css", &stylesheet);
    let css_event = event(&mut stream, "css");
    assert_eq!(event(&mut other, "css"), css_event);
    assert!(css(addr, "/__wf_dev/theme.css?v=1").contains("padding:23px"));

    let header = theme
        .read("header.liquid")
        .replace("<header>", "<header><p>Edited</p>");
    theme.write("header.liquid", &header);
    event(&mut stream, "reload");
    assert!(html(addr, "/", 200).contains("<p>Edited</p>"));
    let mut stale = subscribe(addr, &reconnect_url(&css_event));
    event(&mut stale, "reload");

    theme.write(
        "theme.json",
        theme.read("theme.json").replace("Hallo", "Willkommen"),
    );
    event(&mut stream, "reload");
    assert!(html(addr, "/?locale=de&preset=sky", 200).contains("Willkommen Offen"));

    theme.write("header.liquid", "{{ page.title | raw }}");
    let diagnostic = event(&mut stream, "error");
    assert_eq!(
        diagnostic,
        json!({
            "instance_id": css_event["instance_id"], "doc_rev":3, "css_rev":1,
            "family":"liquid", "code":"unknown-filter",
            "message": r#"header.liquid:1:17 Filter "raw" is not allowed"#,
            "file":"header.liquid", "line":1, "column":17
        })
    );
    let mut reconnected = subscribe(addr, "/__wf_dev/events");
    assert_eq!(event(&mut reconnected, "error"), diagnostic);
    let overlay = html(addr, "/", 500);
    assert!(overlay.contains("data-wf-dev-error"));
    assert!(overlay.contains("header.liquid:1:17"));
    assert!(overlay.contains("unknown-filter"));
    assert!(overlay.contains("/__wf_dev/events"));
    theme.write("header.liquid", &header);
    event(&mut stream, "reload");
    event(&mut reconnected, "reload");
    assert!(html(addr, "/", 200).contains("<p>Edited</p>"));

    theme.write("theme.css", "body { color: red }");
    assert_eq!(event(&mut stream, "error")["family"], "css");
    theme.write("theme.css", stylesheet);
    event(&mut stream, "reload");
    assert!(css(addr, "/__wf_dev/theme.css").contains("padding:23px"));

    shutdown.store(true, Ordering::Relaxed);
    worker.join().unwrap().unwrap();
    let mut remaining = String::new();
    stream.read_to_string(&mut remaining).unwrap();
    assert!(remaining.trim().is_empty());
}

fn reconnect_url(state: &Value) -> String {
    format!(
        "/__wf_dev/events?instance_id={}&doc_rev={}&css_rev={}",
        state["instance_id"].as_str().unwrap(),
        state["doc_rev"],
        state["css_rev"]
    )
}

fn page_revisions(page: &str) -> Value {
    let attribute = |name| {
        page.split_once(&format!("data-{name}=\""))
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap()
    };
    json!({
        "instance_id": attribute("instance-id"),
        "doc_rev": attribute("doc-rev").parse::<u64>().unwrap(),
        "css_rev": attribute("css-rev").parse::<u64>().unwrap(),
    })
}

#[test]
fn css_hot_swap_refreshes_generated_font_faces_and_reconnects_without_reload() {
    // Synthetic WOFF2 with seven untransformed tables and one glyph.
    const FONT: &[u8] = &[
        119, 79, 70, 50, 79, 84, 84, 79, 0, 0, 0, 95, 0, 7, 0, 0, 0, 0, 0, 244, 0, 0, 0, 33, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 1, 54, 2, 36, 3, 4,
        4, 6, 5, 6, 13, 4, 27, 113, 0, 248, 143, 148, 171, 109, 188, 19, 170, 112, 41, 208, 88, 15,
        246, 226, 169, 175, 131, 174, 42, 0, 16, 232, 7, 1, 240, 19, 48, 224, 72,
    ];
    let theme = Theme::new();
    theme.write("assets/demo.woff2", FONT);
    let mut manifest: Value = serde_json::from_str(&theme.read("theme.json")).unwrap();
    manifest["fonts"] = json!([{"family":"Demo","path":"assets/demo.woff2"}]);
    theme.write("theme.json", manifest.to_string());
    theme.write(
        "theme.css",
        format!(
            "@font-face {{ font-family: Demo; src: url(assets/demo.woff2); font-weight: 400 }}\n{}",
            theme.read("theme.css")
        ),
    );
    let server = theme.serve();
    let addr = server.addr;
    let page = html(addr, "/", 200);
    let links: Vec<_> = page
        .lines()
        .filter(|line| line.starts_with("<link data-wf-dev-css"))
        .collect();
    assert_eq!(links.len(), 2);
    assert!(links[0].contains("tokens.css"));
    assert!(links[1].contains("theme.css"));
    let initial = page_revisions(&page);
    assert!(css(addr, "/__wf_dev/tokens.css").contains("font-weight:400;"));
    let mut live = subscribe(addr, &reconnect_url(&initial));
    theme.edit_preserving_mtime("theme.css", "400", "700");
    let swapped = event(&mut live, "css");
    assert_eq!(
        swapped,
        json!({"instance_id":initial["instance_id"], "doc_rev":0,"css_rev":1})
    );
    assert!(css(addr, "/__wf_dev/tokens.css?v=1").contains("font-weight:700;"));

    // A tab which missed this edit gets just the sheets. One which finished
    // swapping gets no replay, and sees the next CSS edit as its first event.
    let mut behind = subscribe(addr, &reconnect_url(&initial));
    assert_eq!(event(&mut behind, "css"), swapped);
    let mut current = subscribe(addr, &reconnect_url(&swapped));
    theme.edit_preserving_mtime("theme.css", "700", "800");
    assert_eq!(event(&mut current, "css")["css_rev"], 2);
    assert!(css(addr, "/__wf_dev/tokens.css?v=2").contains("font-weight:800;"));

    theme.edit_preserving_mtime("theme.json", "Orchard", "Orchids");
    let document = event(&mut current, "reload");
    assert_eq!(document["doc_rev"], 1);
    assert_eq!(document["css_rev"], 2);
    assert!(html(addr, "/", 200).contains("<title>Orchids</title>"));
}

#[test]
fn reconnect_to_restarted_server_reloads_even_with_equal_revisions() {
    let theme = Theme::new();
    let first = theme.serve();
    let initial = page_revisions(&html(first.addr, "/", 200));
    drop(first);
    let second = theme.serve();
    let mut client = subscribe(second.addr, &reconnect_url(&initial));
    let now = event(&mut client, "reload");
    assert_ne!(now["instance_id"], initial["instance_id"]);
    assert_eq!(now["doc_rev"], initial["doc_rev"]);
    assert_eq!(now["css_rev"], initial["css_rev"]);
}

#[test]
fn manifest_syntax_and_duplicate_keys_have_locations_on_initial_page_and_stream() {
    let theme = Theme::new();
    for (source, code, line, column) in [
        (
            "{\n  \"name\": \"🌱\",\n  \"key\": !\n}",
            "invalid-json",
            3,
            10,
        ),
        (
            "{\r\n  \"name\": \"🌱\", \"name\": 2\r\n}",
            "duplicate-key",
            2,
            17,
        ),
    ] {
        theme.write("theme.json", source);
        let server = theme.serve();
        let page = html(server.addr, "/", 500);
        let overlay = page
            .split_once("<pre>")
            .unwrap()
            .1
            .split_once("</pre>")
            .unwrap()
            .0;
        let diagnostic: Value = serde_json::from_str(overlay).unwrap();
        assert_eq!(diagnostic["code"], code);
        assert_eq!(diagnostic["file"], "theme.json");
        assert_eq!(diagnostic["line"], line);
        assert_eq!(diagnostic["column"], column);
        let revisions = page_revisions(&page);
        let mut client = subscribe(server.addr, &reconnect_url(&revisions));
        let payload = event(&mut client, "error");
        for (key, value) in diagnostic
            .as_object()
            .unwrap()
            .iter()
            .chain(revisions.as_object().unwrap())
        {
            assert_eq!(payload[key], *value, "{key}");
        }
    }
}

#[test]
fn fixture_navigation_selects_the_locale_and_keeps_the_preview_settings() {
    let theme = Theme::new();
    let server = theme.serve();
    for (path, locale) in [
        ("/gardens", "en"),
        ("/de", "de"),
        ("/de/gardens", "de"),
        ("/ar", "ar"),
        ("/ar/gardens", "ar"),
        ("/de/archive", "de"),
    ] {
        let page = html(server.addr, &format!("{path}?preset=sky&mode=light"), 200);
        assert!(page.contains(&format!("<html lang=\"{locale}\"")));
        assert!(page.contains(r#"data-mode="light""#));
        assert!(page.contains(&format!(
            "tokens.css?locale={locale}&amp;preset=sky&amp;mode=light"
        )));
    }
    get(server.addr, "/fr/gardens", 404, "text/plain");
}

fn run_client_test(test: &str) {
    use rquickjs::{CatchResultExt, Context, Runtime};

    let runtime = Runtime::new().unwrap();
    let context = Context::full(&runtime).unwrap();
    context.with(|ctx| {
        for script in [
            include_str!("dev_client.js"),
            include_str!("../src/theme/dev/client.js"),
            test,
        ] {
            ctx.eval::<(), _>(script)
                .catch(&ctx)
                .unwrap_or_else(|error| panic!("{error}"));
        }
    });
}

#[test]
fn client_swaps_both_stylesheets_then_reconnects_with_the_applied_revision() {
    run_client_test("swapAndReconnect()");
}

#[test]
fn client_discards_superseded_or_failed_swaps() {
    run_client_test("interruptedSwap()");
}

#[test]
fn client_scopes_escape_and_preserves_navigation_settings() {
    run_client_test("disclosureAndNavigation()");
}

#[test]
fn client_recovers_from_error_overlays() {
    run_client_test("overlayRecovery()");
}

#[test]
fn watcher_bounds_empty_directories_and_recovers_when_removed() {
    let theme = Theme::new();
    let excess = theme.0.join("empty");
    fs::create_dir(&excess).unwrap();
    for index in 0..513 {
        fs::create_dir(excess.join(index.to_string())).unwrap();
    }
    let server = theme.serve();
    let mut stream = subscribe(server.addr, "/__wf_dev/events");
    let error = event(&mut stream, "error");
    assert_eq!(error["code"], "bundle-limit");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("directory entries")
    );
    fs::remove_dir_all(excess).unwrap();
    event(&mut stream, "reload");
    assert!(html(server.addr, "/", 200).contains("<title>Orchard</title>"));
}
