//! Loopback-only preview of a local theme. QuickJS and all open event streams
//! live on the serving thread, so a change publishes one coherent generation.

mod http;
mod page;
mod watch;

use std::collections::VecDeque;
use std::hash::{BuildHasher, RandomState};
use std::io::{self, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{fmt, thread};

use clap::Args;
use serde::Serialize;

use super::{read_bundle, supplied_metadata, unsafe_path};
use crate::CliError;
use crate::diagnostics::{self, Family};
use crate::renderer::{
    BundleEntry, PreparedPreview, PreviewBundle, PreviewRequest, Renderer, RuntimeLimits, fixtures,
};

const POLL_INTERVAL: Duration = Duration::from_millis(200);
const DEFAULT_HOST: &str = "127.0.0.1";
const DEFAULT_PORT: u16 = 4173;

#[derive(Debug, Args)]
pub struct DevOptions {
    /// Theme directory
    #[arg(default_value = ".")]
    pub path: PathBuf,
    /// Loopback IP address or localhost
    #[arg(long, default_value = DEFAULT_HOST)]
    pub host: String,
    /// Port to listen on (0 selects an available port)
    #[arg(long, default_value_t = DEFAULT_PORT)]
    pub port: u16,
    /// Built-in preview scenario
    #[arg(long, default_value = "default", value_name = "ID")]
    pub scenario: String,
    /// List built-in scenarios and exit without starting a server
    #[arg(long, conflicts_with = "scenario")]
    pub list_scenarios: bool,
    /// Override the scenario's initial locale
    #[arg(long, value_parser = ["en", "de", "ar"])]
    pub locale: Option<String>,
    /// Apply a preset from theme.json
    #[arg(long, value_name = "KEY")]
    pub preset: Option<String>,
    /// Override the theme's color mode
    #[arg(long, value_parser = ["light", "dark"])]
    pub mode: Option<String>,
}

impl Default for DevOptions {
    fn default() -> Self {
        Self {
            path: ".".into(),
            host: DEFAULT_HOST.into(),
            port: DEFAULT_PORT,
            scenario: "default".into(),
            list_scenarios: false,
            locale: None,
            preset: None,
            mode: None,
        }
    }
}

pub struct DevServer {
    listener: TcpListener,
    address: SocketAddr,
    path: PathBuf,
    defaults: PreviewRequest,
    block_slot: Option<String>,
    catalog_json: Vec<u8>,
    shutdown: Arc<AtomicBool>,
}

fn server_error(error: io::Error) -> CliError {
    CliError::new(Family::Network, "dev-server", error.to_string())
}

fn check_directory(path: &Path) -> Result<(), CliError> {
    if !supplied_metadata(path)?.is_dir() {
        return Err(unsafe_path(path, "Expected a project directory"));
    }
    Ok(())
}

impl DevServer {
    pub fn bind(options: DevOptions) -> Result<Self, CliError> {
        // Never resolve a supplied name through DNS.
        let host = match options.host.as_str() {
            "localhost" => IpAddr::V4(Ipv4Addr::LOCALHOST),
            value => value
                .parse::<IpAddr>()
                .ok()
                .filter(IpAddr::is_loopback)
                .ok_or_else(|| {
                    CliError::new(
                        Family::Cli,
                        "invalid-arguments",
                        "--host must be a loopback address or localhost",
                    )
                })?,
        };
        let defaults = PreviewRequest {
            scenario: options.scenario,
            locale: options.locale,
            preset: options.preset,
            mode: options.mode,
        };
        defaults.check()?;
        let catalog_json = serde_json::to_vec(fixtures::catalog()?).map_err(|error| {
            CliError::new(Family::Internal, "invalid-fixtures", error.to_string())
        })?;
        check_directory(&options.path)?;
        let listener = TcpListener::bind((host, options.port)).map_err(server_error)?;
        listener.set_nonblocking(true).map_err(server_error)?;
        let address = listener.local_addr().map_err(server_error)?;
        Ok(Self {
            listener,
            address,
            path: options.path,
            defaults,
            block_slot: None,
            catalog_json,
            shutdown: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.address
    }

    pub fn shutdown_handle(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.shutdown)
    }

    /// Render directly from disk without starting the event loop.
    pub fn render_once(&self, request: &PreviewRequest) -> Result<PreviewBundle, CliError> {
        check_directory(&self.path)?;
        let renderer = Renderer::new(RuntimeLimits::default())?;
        let entries = read_bundle(&self.path, &renderer.bundle_limits()?)?;
        renderer.render_preview(&entries, request)
    }

    pub fn run(self) -> Result<(), CliError> {
        self.serve(RuntimeLimits::default(), || Ok(()))
    }

    fn serve(
        self,
        runtime: RuntimeLimits,
        ready: impl FnOnce() -> Result<(), CliError>,
    ) -> Result<(), CliError> {
        let renderer = Renderer::new(runtime)?;
        let limits = renderer.bundle_limits()?;
        let mut watcher = watch::Watcher::default();
        let initial = watcher
            .poll(&self.path, &limits, self.block_slot.is_some())
            .expect("first scan always produces a result");
        let mut revisions = Revisions::new(self.block_slot.is_some());
        let mut preview = Preview::new(&renderer, initial.entries, self.block_slot.as_deref());
        ready()?;
        let mut pending = http::Connections::default();
        let mut clients: Vec<Subscriber> = Vec::new();
        let mut next_poll = Instant::now() + POLL_INTERVAL;
        let mut heartbeat = Instant::now();

        while !self.shutdown.load(Ordering::Relaxed) {
            if Instant::now() >= next_poll {
                if let Some(change) = watcher.poll(&self.path, &limits, self.block_slot.is_some()) {
                    let next = Preview::new(&renderer, change.entries, self.block_slot.as_deref());
                    // Block CSS determines the scope attribute in the document too.
                    let update = if preview.block_tenant() != next.block_tenant() {
                        Update::Reload
                    } else {
                        change.update
                    };
                    preview = next;
                    match update {
                        Update::Css => revisions.css_rev += 1,
                        Update::Reload => revisions.doc_rev += 1,
                    }
                    clients.retain_mut(|client| {
                        client
                            .update(&mut preview, &revisions, Some(update))
                            .is_ok()
                    });
                }
                next_poll = Instant::now() + POLL_INTERVAL;
            }
            if heartbeat.elapsed() > Duration::from_secs(10) {
                clients.retain_mut(|client| client.stream.write_all(b": ping\n\n").is_ok());
                heartbeat = Instant::now();
            }
            http::poll(&self.listener, &mut pending, |stream, target| {
                self.respond(stream, target, &mut preview, &revisions, &mut clients)
            })
            .map_err(server_error)?;
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    fn respond(
        &self,
        mut stream: TcpStream,
        target: &str,
        preview: &mut Preview<'_>,
        revisions: &Revisions,
        clients: &mut Vec<Subscriber>,
    ) -> Option<http::Response> {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let locale = match path {
            "/" | "/__wf_dev/tokens.css" | "/__wf_dev/theme.css" | "/__wf_dev/events" => None,
            "/__wf_dev/scenarios" => {
                return Some(http::ok(
                    stream,
                    "application/json; charset=utf-8",
                    &self.catalog_json,
                ));
            }
            "/media/garden/w480" | "/media/garden/w960" => {
                return Some(http::ok(
                    stream,
                    "image/svg+xml",
                    include_bytes!("dev/hills.svg"),
                ));
            }
            _ => match page::fixture_locale(path) {
                Some(locale) => Some(locale),
                None => {
                    return Some(match preview.asset(path) {
                        Some(bytes) => http::ok(stream, http::asset_type(path), bytes),
                        None => http::not_found(stream),
                    });
                }
            },
        };
        let Some(mut request) = page::selection(&self.defaults, query) else {
            return Some(http::bad_request(stream));
        };
        if let Some(locale) = locale {
            request.locale = Some(locale.into());
        }
        if path == "/__wf_dev/events" {
            if clients.len() >= 64 {
                return Some(http::bad_request(stream));
            }
            // Event streams stay non-blocking. Drop a backlogged subscriber;
            // it can reconnect with the revisions actually applied in the tab.
            http::start_events(&mut stream).ok()?;
            let mut client = Subscriber {
                stream,
                request,
                failed: false,
            };
            client
                .update(preview, revisions, revisions.missed(query))
                .ok()?;
            clients.push(client);
            return None;
        }
        Some(match preview.get(&request) {
            Ok(bundle) => match path {
                "/__wf_dev/tokens.css" => http::ok(
                    stream,
                    "text/css; charset=utf-8",
                    bundle.token_css.as_bytes(),
                ),
                "/__wf_dev/theme.css" => http::ok(
                    stream,
                    "text/css; charset=utf-8",
                    bundle.theme_css.as_bytes(),
                ),
                _ => http::html(
                    stream,
                    "200 OK",
                    &page::document(bundle, &request, revisions),
                ),
            },
            Err(error) => http::html(
                stream,
                "500 Internal Server Error",
                &page::error(error, &request, revisions),
            ),
        })
    }
}

#[derive(Clone, Copy)]
enum Update {
    Css,
    Reload,
}

#[derive(Serialize)]
struct Revisions {
    #[serde(skip)]
    error_title: &'static str,
    instance_id: String,
    doc_rev: u64,
    css_rev: u64,
}

impl Revisions {
    fn new(block: bool) -> Self {
        // A fresh random hash seed distinguishes even restarts on the same port.
        let id = RandomState::new().hash_one(());
        Self {
            error_title: if block {
                "Block preview error"
            } else {
                "Theme preview error"
            },
            instance_id: format!("{id:016x}"),
            doc_rev: 0,
            css_rev: 0,
        }
    }

    fn missed(&self, query: &str) -> Option<Update> {
        let mut instance = None;
        let mut doc = None;
        let mut css = None;
        for (key, value) in query.split('&').filter_map(|field| field.split_once('=')) {
            match key {
                "instance_id" => instance = Some(value),
                "doc_rev" => doc = Some(value),
                "css_rev" => css = Some(value),
                _ => {}
            }
        }
        // A bare subscription starts at the current revision.
        if instance.is_none() && doc.is_none() && css.is_none() {
            return None;
        }
        if instance != Some(&self.instance_id)
            || doc.and_then(|v| v.parse().ok()) != Some(self.doc_rev)
        {
            Some(Update::Reload)
        } else if css.and_then(|v| v.parse().ok()) != Some(self.css_rev) {
            Some(Update::Css)
        } else {
            None
        }
    }
}

struct Preview<'a> {
    source: Result<PreparedPreview<'a>, CliError>,
    pages: VecDeque<(PreviewRequest, Result<PreviewBundle, CliError>)>,
}

impl<'a> Preview<'a> {
    fn new(
        renderer: &'a Renderer,
        entries: Result<Vec<BundleEntry>, CliError>,
        slot: Option<&str>,
    ) -> Self {
        Self {
            source: entries.and_then(|entries| match slot {
                Some(slot) => renderer.prepare_block(&entries, slot),
                None => renderer.prepare_preview(&entries),
            }),
            pages: VecDeque::new(),
        }
    }

    fn block_tenant(&self) -> Option<u32> {
        self.source.as_ref().ok()?.block_tenant
    }

    // Exact matches only. Relative URLs in compiled CSS and generated
    // @font-face rules resolve against the /__wf_dev/ directory.
    fn asset(&self, path: &str) -> Option<&[u8]> {
        let source = self.source.as_ref().ok()?;
        let assets = &source.assets;
        if let Some((prefix, directory)) = &source.block_paths {
            let name = match path.strip_prefix(prefix) {
                Some(name) => name.to_owned(),
                None => format!("{directory}{}", path.strip_prefix("/__wf_dev/")?),
            };
            return assets.get(&name).map(Vec::as_slice);
        }
        let name = path
            .strip_prefix("/themes/dev/")
            .or_else(|| path.strip_prefix("/__wf_dev/"))?;
        assets
            .get(name)
            .or_else(|| assets.get(path.strip_prefix("/__wf_dev/assets/")?))
            .map(Vec::as_slice)
    }

    fn get(&mut self, request: &PreviewRequest) -> Result<&PreviewBundle, &CliError> {
        let source = self.source.as_ref()?;
        if let Some(index) = self.pages.iter().position(|(key, _)| key == request) {
            return self.pages[index].1.as_ref();
        }
        // Bound memory even when many different query strings are requested.
        if self.pages.len() == 6 {
            self.pages.pop_front();
        }
        self.pages
            .push_back((request.clone(), source.render(request)));
        self.pages.back().unwrap().1.as_ref()
    }
}

struct Subscriber {
    stream: TcpStream,
    request: PreviewRequest,
    failed: bool,
}

#[derive(Serialize)]
struct Event<'a> {
    #[serde(flatten)]
    revisions: &'a Revisions,
    #[serde(flatten)]
    error: Option<&'a CliError>,
}

impl Subscriber {
    fn update(
        &mut self,
        preview: &mut Preview<'_>,
        revisions: &Revisions,
        update: Option<Update>,
    ) -> io::Result<()> {
        let error = preview.get(&self.request).err();
        let event = match (error, update) {
            (Some(_), _) => "error",
            (None, None) => return Ok(()),
            (None, Some(Update::Css)) if !self.failed => "css",
            (None, Some(_)) => "reload",
        };
        self.failed = error.is_some();
        let data = serde_json::to_string(&Event { revisions, error })?;
        self.stream
            .write_all(format!("event: {event}\ndata: {data}\n\n").as_bytes())
    }
}

#[derive(Serialize)]
struct Started {
    #[serde(skip)]
    kind: &'static str,
    url: String,
}

impl fmt::Display for Started {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} preview at {} (Ctrl+C to stop)", self.kind, self.url)
    }
}

pub(crate) fn run(options: DevOptions, json: bool) -> Result<(), CliError> {
    if options.list_scenarios {
        return diagnostics::success("data", fixtures::catalog()?, json);
    }
    start(options, None, json)
}

pub(crate) fn start(options: DevOptions, slot: Option<String>, json: bool) -> Result<(), CliError> {
    let kind = if slot.is_some() { "Block" } else { "Theme" };
    let mut server = DevServer::bind(options)?;
    server.block_slot = slot;
    let url = format!("http://{}/", server.local_addr());
    server.serve(RuntimeLimits::default(), || {
        diagnostics::success("data", Started { kind, url }, json)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renderer_startup_failure_never_announces_success() {
        let server = DevServer::bind(DevOptions {
            port: 0,
            ..Default::default()
        })
        .unwrap();
        let limits = RuntimeLimits {
            memory_limit_bytes: 1,
            ..Default::default()
        };
        let error = server
            .serve(limits, || panic!("announced a failed startup"))
            .unwrap_err();
        assert_eq!(error.code, "renderer-memory-limit");
    }
}
