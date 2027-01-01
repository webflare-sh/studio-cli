mod common;
#[path = "common/dev.rs"]
mod dev;

use std::collections::BTreeMap;
use std::fs;
use std::net::SocketAddr;

use common::{Theme, cli, run, sources};
use dev::{Process, css, get, html};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use webflare_studio::renderer::fixtures::{FIXTURES_DIGEST, verify_fixtures};

const SCENARIOS: [(&str, &str); 7] = [
    ("default", "en"),
    ("multilingual-de", "de"),
    ("rtl-ar", "ar"),
    ("legacy-intro", "en"),
    ("section-modes", "en"),
    ("settings-all", "de"),
    ("forms-and-consent", "en"),
];

fn sha256(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

#[test]
fn fixtures_only_reference_reserved_hosts() {
    for (id, _) in SCENARIOS {
        let bytes = fs::read(format!("embedded/fixtures/{id}.json")).unwrap();
        let fixture: Value = serde_json::from_slice(&bytes).unwrap();
        let check_host = |host: &str| {
            assert!(
                matches!(host, "garden.test" | "example.invalid"),
                "{id}: unexpected fixture host {host:?}"
            );
        };
        if let Some(tenant) = fixture.pointer("/snapshot/tenant") {
            check_host(tenant["host"].as_str().unwrap());
        }
        // Normalize escaped slashes and check every URL, including srcset entries.
        for url in fixture.to_string().split("//").skip(1) {
            check_host(url.split(['/', '?', '#', '"', ' ']).next().unwrap());
        }
    }
}

#[test]
fn pinned_manifest_covers_the_exact_inventory_and_rejects_tampering() {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir("embedded/fixtures").unwrap() {
        let entry = entry.unwrap();
        assert!(entry.file_type().unwrap().is_file());
        files.insert(
            entry.file_name().into_string().unwrap(),
            fs::read(entry.path()).unwrap(),
        );
    }
    let bytes = files.remove("manifest.json").unwrap();
    let mut manifest: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(format!("{manifest}\n").as_bytes(), bytes);
    assert_eq!(manifest["contentApiVersion"], 4);
    let digest = manifest.as_object_mut().unwrap().remove("digest").unwrap();
    assert_eq!(digest, sha256(format!("{manifest}\n").as_bytes()));
    assert_eq!(digest, FIXTURES_DIGEST);
    assert_eq!(files.len(), SCENARIOS.len());
    for (id, _) in SCENARIOS {
        let path = format!("{id}.json");
        assert_eq!(manifest["files"][&path], sha256(&files[&path]));
    }

    let mut inventory: Vec<_> = files
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    verify_fixtures(&bytes, &inventory).unwrap();
    assert!(verify_fixtures(&bytes, &inventory[1..]).is_err());
    inventory.push(("extra.json", b"{}"));
    assert!(verify_fixtures(&bytes, &inventory).is_err());
    inventory.pop();
    inventory[0].1 = b"{}";
    let error = verify_fixtures(&bytes, &inventory).unwrap_err();
    assert_eq!(error.code, "invalid-fixtures");
    assert!(error.message.contains("SHA-256 mismatch"));

    // Even replacing the file hash and recomputing the manifest cannot change the pin.
    manifest["files"][inventory[0].0] = sha256(b"{}").into();
    manifest["digest"] = sha256(format!("{manifest}\n").as_bytes()).into();
    let error = verify_fixtures(&serde_json::to_vec(&manifest).unwrap(), &inventory).unwrap_err();
    assert!(error.message.contains("manifest digest mismatch"));
}

fn starter() -> Theme {
    let theme = Theme::empty();
    run(cli("init").args(["--no-input", "--dir"]).arg(&theme.0), 0);
    theme
}

// Keep the platform's 13 fallbacks. Expose all setting types in the header
// so missing, null, empty, zero and false can be distinguished in actual Liquid.
fn fallback() -> Theme {
    let theme = Theme::fixture("fallback");
    let mut manifest = theme.manifest();
    manifest["settingsSchema"].as_array_mut().unwrap().extend([
        json!({"type":"font","id":"bodyFont","label":{"en":"Font"},
            "token":"--wf-font-body","options":["Inter","system-ui"],"default":"Inter"}),
        json!({"type":"select","id":"colorMode","label":{"en":"Mode"},"default":"light",
            "options":[{"value":"light","label":{"en":"Light"}},{"value":"dark","label":{"en":"Dark"}}]}),
        json!({"type":"text","id":"signature","label":{"en":"Signature"},"default":"Anonymous"}),
        json!({"type":"text","id":"notice","localized":true,"label":{"en":"Notice"},
            "default":{"en":"News","de":"Neuigkeiten"}}),
    ]);
    theme.write("theme.json", manifest.to_string());
    let header = String::from_utf8(sources(&theme)["header.liquid"].clone()).unwrap();
    let fields = r#"
        <p>{{ settings.ink }}|{{ settings.gap }}|{{ settings.showName }}|{{ settings.colorMode }}|{{ settings.bodyFont }}|{{ settings.signature }}</p>
        <p>{% if settings.note == nil %}cleared{% else %}{{ settings.note }}{% endif %}|{% if settings.notice == '' %}empty{% else %}{{ settings.notice }}{% endif %}</p>
        {% if settings.logo %}<img src="{{ settings.logo.src }}" alt="{{ settings.logo.alt }}">{% endif %}
        {% if settings.more %}{% wf_link settings.more %}More notes{% endwf_link %}{% endif %}
    </header>"#;
    theme.write("header.liquid", header.replace("</header>", fields));
    theme
}

#[test]
fn partial_localized_presets_preserve_explicit_scenario_clears() {
    let theme = starter();
    let mut manifest = theme.manifest();
    manifest["settingsSchema"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "type": "text", "id": "note", "localized": true, "label": {"en": "Note"}
        }));
    manifest["presets"] = json!([{
        "key": "summer", "label": {"en": "Summer"},
        "values": {"tagline": {"en": "Summer"}, "note": {"en": "Open late"}}
    }]);
    theme.write("theme.json", manifest.to_string());
    theme.write(
        "header.liquid",
        r#"<header>
        <p>{% if settings.tagline == '' %}empty{% else %}{{ settings.tagline }}{% endif %}|{% if settings.note == nil %}cleared{% else %}{{ settings.note }}{% endif %}</p>
        </header>"#,
    );
    let (_server, addr) = Process::start(&theme.0, &[]);
    for (locale, expected) in [
        ("en", "<p>Summer|Open late</p>"),
        ("ar", "<p>empty|Open late</p>"),
        ("de", "<p>Summer|cleared</p>"),
    ] {
        let path = format!("/?scenario=settings-all&preset=summer&locale={locale}");
        assert!(
            html(addr, &path, 200).contains(expected),
            "{locale}: {expected}"
        );
    }
}

#[test]
fn listing_scenarios_conflicts_with_an_explicit_scenario() {
    for scenario in ["unknown", "default"] {
        let error = run(
            cli("dev").args(["--scenario", scenario, "--list-scenarios"]),
            2,
        );
        markers(&error, &["--scenario", "--list-scenarios"]);
    }
}

#[test]
fn cli_and_loopback_list_the_same_scenarios_and_reject_unknown_ids() {
    let empty = Theme::empty();
    let human = run(cli("dev").current_dir(&empty.0).arg("--list-scenarios"), 0);
    let listing: Value = serde_json::from_str(&run(
        cli("dev")
            .current_dir(&empty.0)
            .args(["--list-scenarios", "--json"]),
        0,
    ))
    .unwrap();
    assert_eq!(listing["schemaVersion"], 1);
    assert_eq!(listing["ok"], true);
    let entries = listing["data"]["scenarios"].as_array().unwrap();
    assert_eq!(entries.len(), SCENARIOS.len());
    for (scenario, (id, locale)) in entries.iter().zip(SCENARIOS) {
        assert_eq!(scenario["id"], id);
        assert_eq!(scenario["locale"], locale);
        let description = scenario["description"].as_str().unwrap();
        assert!(!description.is_empty());
        assert!(
            human.lines().any(
                |line| line.split_whitespace().next() == Some(id) && line.contains(description)
            )
        );
    }
    let error: Value = serde_json::from_str(&run(
        cli("dev")
            .current_dir(&empty.0)
            .args(["missing", "--scenario", "unknown", "--json"]),
        2,
    ))
    .unwrap();
    assert_eq!(error["error"]["code"], "invalid-arguments");
    assert!(
        error["error"]["hint"]
            .as_str()
            .unwrap()
            .contains("--list-scenarios")
    );

    let theme = starter();
    let (_server, addr) = Process::start(&theme.0, &["--scenario", "rtl-ar"]);
    let catalog: Value =
        serde_json::from_slice(&get(addr, "/__wf_dev/scenarios", 200, "application/json")).unwrap();
    assert_eq!(catalog, listing["data"]);
    assert!(html(addr, "/", 200).contains(r#"<html lang="ar" dir="rtl">"#));
    for path in [
        "/?scenario=",
        "/?scenario=unknown",
        "/?scenario=../default",
        "/?scenario=unknown&scenario=default",
        "/?scenario=default&locale=ar&scenario=rtl-ar",
        "/?scenario=default&%73cenario=default",
        "/__wf_dev/events?scenario=unknown",
        "/__wf_dev/events?scenario=default&scenario=default",
        "/__wf_dev/tokens.css?scenario=unknown",
        "/__wf_dev/theme.css?scenario=default&scenario=rtl-ar",
    ] {
        get(addr, path, 400, "text/plain");
    }
    assert!(html(addr, "/?scenario=default", 200).contains(r#"<html lang="en" dir="ltr">"#));
    let query = "locale=en&scenario=settings-all&preset=dark&mode=light";
    let page = html(addr, &format!("/?{query}"), 200);
    markers(
        &page,
        &[
            r#"<html lang="en" dir="ltr">"#,
            r#"data-mode="light""#,
            "Garden notebook",
            "tokens.css?locale=en&amp;preset=dark&amp;mode=light&amp;scenario=settings-all",
            "theme.css?locale=en&amp;preset=dark&amp;mode=light&amp;scenario=settings-all",
        ],
    );
    let tokens = css(addr, &format!("/__wf_dev/tokens.css?{query}"));
    markers(&tokens, &["--wf-primary:#a6cbd6;", "--wf-radius-md:16px;"]);
    assert!(html(addr, "/", 200).contains(r#"<html lang="ar" dir="rtl">"#));
}

#[track_caller]
fn markers(text: &str, markers: &[&str]) {
    for marker in markers {
        assert!(text.contains(marker), "Missing {marker:?}");
    }
}

fn check_default(page: &str, starter: bool) {
    markers(
        page,
        &[
            "<h1>Gardens for every season</h1>",
            r#"<form data-wf-form="""#,
            "<aside data-wf-consent",
            "Open Gardens",
        ],
    );
    for (block, class) in [
        ("hero", "hero"),
        ("columns", "columns"),
        ("richText", "prose"),
        ("image", "image"),
        ("features", "features"),
        ("cta", "cta"),
        ("form", "form"),
        ("stats", "stats"),
        ("testimonials", "testimonials"),
        ("faq", "faq"),
        ("steps", "steps"),
        ("logoCloud", "logos"),
        ("pageCards", "pages"),
    ] {
        let needle = if starter {
            format!("class=\"starter-{class}")
        } else {
            format!("data-fallback=\"{block}\"")
        };
        assert!(page.contains(&needle), "Missing {block}");
    }
}

fn check_settings(addr: SocketAddr, page: &str, starter: bool) {
    markers(
        page,
        &[
            "<h1>Gartennotizen</h1>",
            r#"data-mode="dark""#,
            "Notes from the greenhouse",
            r#"alt="Orchard emblem""#,
            r#"src="/media/garden/w480""#,
        ],
    );
    let tokens = css(addr, "/__wf_dev/tokens.css?scenario=settings-all");
    markers(
        &tokens,
        &["--wf-primary:#286044;", "--wf-font-body:system-ui;"],
    );
    if starter {
        markers(&tokens, &["--wf-accent:#d49b4d;", "--wf-radius-md:16px;"]);
        assert!(!page.contains("<span>Offene Gärten</span>"));
        let arabic = html(addr, "/?scenario=settings-all&locale=ar", 200);
        assert!(!arabic.contains("Notes from the greenhouse"));
    } else {
        markers(
            page,
            &[
                "<p>#286044|0|false|dark|system-ui|Garden team</p>",
                "<p>cleared|empty</p>",
                r#"<a href="/de/archive">More notes</a>"#,
            ],
        );
        assert!(tokens.contains("--wf-theme-gap:0rem"));
        let english = html(addr, "/?scenario=settings-all&locale=en", 200);
        markers(
            &english,
            &[
                "<p>Open daily|New beds</p>",
                r#"<a href="/archive">More notes</a>"#,
            ],
        );
    }
}

fn check_forms(page: &str, starter: bool) {
    assert_eq!(
        page.matches(r#"<form data-wf-form="" data-wf-turnstile="mock""#)
            .count(),
        3
    );
    let columns = if starter {
        r#"class="starter-columns"#
    } else {
        r#"data-fallback="columns""#
    };
    let (root, nested) = page.split_once(columns).unwrap();
    markers(
        root,
        &[
            "<h2>Plan a visit</h2>",
            r#"<select name="season" required>"#,
            r#"<textarea name="message">"#,
        ],
    );
    markers(
        nested,
        &[
            "<h2>Garden bulletin</h2>",
            "<h2>Walking group</h2>",
            r#"data-success="Subscription preview complete.""#,
            r#"data-success="Walk request received.""#,
            r#"<aside data-wf-consent role="region" aria-label="Cookies">"#,
            "<button>Accept all</button>",
            "<button>Reject all</button>",
            "<summary>Cookie settings</summary>",
            "checked disabled> Essential",
            r#"<input type="checkbox" name="analytics"> Analytics"#,
            "<button>Save preferences</button>",
            "event.preventDefault()",
        ],
    );
    assert!(!page.contains("/api/forms/"));
}

fn check_locale(addr: SocketAddr, query: &str, locale: &str) -> String {
    let page = html(addr, &format!("/?{query}"), 200);
    let direction = if locale == "ar" { "rtl" } else { "ltr" };
    assert!(page.contains(&format!(r#"<html lang="{locale}" dir="{direction}">"#)));
    assert!(
        !page.contains("#privacy"),
        "{query}: missing privacy target"
    );
    assert!(!page.contains("<script src="), "{query}: script resource");

    let token_css = css(addr, &format!("/__wf_dev/tokens.css?{query}"));
    let theme_css = css(addr, &format!("/__wf_dev/theme.css?{query}"));
    for (resource, text) in [
        ("HTML", &page),
        ("tokens.css", &token_css),
        ("theme.css", &theme_css),
    ] {
        for line in text.lines() {
            // Ignore the inline client's comment prefix. Both absolute and
            // protocol-relative network URLs contain a double slash.
            let line = line.trim_start().strip_prefix("// ").unwrap_or(line);
            assert!(!line.contains("//"), "{resource}?{query}: {line}");
        }
    }
    page
}

fn check_scenarios(theme: &Theme, starter: bool) {
    let validation: Value = serde_json::from_str(&run(theme.validate().arg("--json"), 0)).unwrap();
    let report = &validation["validation"];
    let custom = if starter { 13 } else { 0 };
    assert_eq!(report["templateBlocks"].as_array().unwrap().len(), custom);
    assert_eq!(
        report["fallbackBlocks"].as_array().unwrap().len(),
        13 - custom
    );
    let (_server, addr) = Process::start(&theme.0, &[]);
    let default = html(addr, "/", 200);
    for (id, locale) in SCENARIOS {
        let page = check_locale(addr, &format!("scenario={id}"), locale);
        for other in ["en", "de", "ar"].into_iter().filter(|l| *l != locale) {
            check_locale(addr, &format!("scenario={id}&locale={other}"), other);
        }
        assert_eq!(page.contains("data-fallback="), !starter, "{id}");
        markers(
            &page,
            &[
                r#"href="/gardens" hreflang="en" lang="en">English</a>"#,
                r#"href="/de/gardens" hreflang="de" lang="de">Deutsch</a>"#,
                r#"href="/ar/gardens" hreflang="ar" lang="ar">العربية</a>"#,
            ],
        );
        match id {
            "default" => {
                assert_eq!(page, default);
                check_default(&page, starter);
            }
            "multilingual-de" => markers(
                &page,
                &[
                    "<h1>Gärten für jede Jahreszeit</h1>",
                    "Ein Garten für alle",
                    "E-Mail-Adresse",
                ],
            ),
            "rtl-ar" => markers(
                &page,
                &["<h1>حدائقنا</h1>", "حديقة للجميع", "البريد الإلكتروني"],
            ),
            "legacy-intro" => {
                let intro = page.split_once("</section>").unwrap().0;
                markers(
                    intro,
                    &[
                        r#"<h1>The old orchard</h1><section data-color-mode="light" data-intro="left""#,
                        "A walk through time.",
                        "These trees grew from saved seeds.",
                        "Read the journal",
                    ],
                );
                assert!(page.contains("View the map"));
                if !starter {
                    assert!(page.contains(r#"data-after-image="true" data-fallback="cta""#));
                }
            }
            "section-modes" => {
                markers(
                    &page,
                    &[
                        r#"<section data-color-mode="light" data-spacing="regular" data-width="regular" id="gate">"#,
                        r#"<section data-color-mode="light" data-spacing="compact" data-width="large" id="meadow">"#,
                        r#"<section data-color-mode="dark" data-spacing="none" data-width="full" id="grove">"#,
                    ],
                );
                let dark = html(addr, "/?scenario=section-modes&mode=dark", 200);
                markers(
                    &dark,
                    &[
                        r#"<section data-color-mode="dark" data-spacing="regular" data-width="regular" id="gate">"#,
                        r#"<section data-color-mode="light" data-spacing="compact" data-width="large" id="meadow">"#,
                    ],
                );
            }
            "settings-all" => check_settings(addr, &page, starter),
            "forms-and-consent" => check_forms(&page, starter),
            _ => unreachable!(),
        }
    }
}

#[test]
fn all_scenarios_render_offline_in_initialized_starter() {
    check_scenarios(&starter(), true);
}

#[test]
fn all_scenarios_render_offline_with_platform_fallbacks() {
    check_scenarios(&fallback(), false);
}

#[test]
fn legacy_actions_expose_distinct_liquid_positions() {
    let theme = starter();
    theme.write(
        "blocks/cta.liquid",
        r#"<p>{{ block.link.label }}|{{ section.intro }}|{{ position.afterImage }}|{{ position.splitLayout }}</p>"#,
    );
    let (_server, addr) = Process::start(&theme.0, &["--scenario", "legacy-intro"]);
    let page = html(addr, "/", 200);
    markers(
        &page,
        &[
            "<p>Read the journal|true|false|false</p>",
            "<p>View the map|false|true|true</p>",
        ],
    );
}
