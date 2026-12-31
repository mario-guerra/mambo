//! MAMBO-8-01 §2.5 — the fidelity harness's *lint* half.
//!
//! The golden-fixture half lives next to the renderers (`src/lib.rs`,
//! `mod tests::fixtures`): it renders every row state, the empty
//! your-move case and a full run view, asserts the component inventory
//! and writes the pages to `tests/fixtures-rendered/` for the
//! operator's AC8 verdict.
//!
//! This file is the standing tripwire over the *design system* itself.
//! The brand's semantic colors are not decoration — they are claims:
//!
//!   * emerald says **verified / pass**,
//!   * vermilion says **hold / refusal**,
//!   * amber says **brand, attention, your move**,
//!   * neutral says **artifact** (PLAN, GO, EMITTED, ACCEPTED, roles,
//!     planes, queue depths that are not refusals).
//!
//! A dashboard that paints an artifact emerald is lying about evidence.
//! So the stylesheet and the templates are parsed here and the colored
//! class names are held to an allowlist of verified/refusal state
//! names, the tilt is held to a single element, and the rendered pages
//! are held to zero external origins.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use dashboard::{DashboardState, read_only_pool, router};
use tower::ServiceExt;

/// Class names that are allowed to carry **emerald** — each one names a
/// verified or passing state, never an artifact.
const EMERALD_STATES: [&str; 7] = [
    "verified",
    "pass",
    "merged",
    "stamp-merged",
    "resolved",
    // The mockup's live indicator: the dot that says the page's own
    // feed is connected is emerald in the ground truth (§2.1), and it
    // is the one emerald that names a connection rather than a verdict.
    // It is licensed here by name so it cannot spread.
    "live",
    // Operator palette decision (2026-12): a completed stage reads
    // green at a glance — green means done, amber means working,
    // vermilion means stopped. `done` renders *dimmed* emerald so the
    // full-strength tone stays reserved for verified claims.
    "done",
];

/// Class names that are allowed to carry **vermilion** — each one names
/// a hold, a refusal or an unreadable record, never an artifact and
/// never a merely-slow pipeline (that is amber).
const VERMILION_STATES: [&str; 8] = [
    "hold",
    "rejected",
    "stamp-rejected",
    "escalated",
    "refused",
    "unreadable",
    "defect",
    "k-error",
];

/// Structural carriers: the component a state class is painted *onto*.
/// These are not state names, so they are exempt from the allowlist —
/// but the state class sitting beside them is not.
const CARRIERS: [&str; 20] = [
    "chain-line",
    // The page header's live indicator is structure; `.live` is the
    // state class that licenses its color.
    "page-head",
    "sub",
    "dot",
    "chain-pill",
    "kpi",
    "value",
    "seg-dot",
    "pill",
    "stage",
    "track",
    "node",
    "s-sub",
    "tag",
    "ev",
    "evidence",
    "t-entry",
    "t-error",
    "defects",
    "strip",
];

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(relative: &str) -> String {
    let path = crate_dir().join(relative);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

/// Every `selector { body }` pair in a stylesheet, including the ones
/// nested inside `@media` blocks (whose own `@media (...)` prelude is
/// skipped because its body still contains braces).
fn rules(css: &str) -> Vec<(String, String)> {
    let css = strip_comments(css);
    let css = css.as_str();
    let mut rules = Vec::new();
    let mut selector = String::new();
    let mut body = String::new();
    let mut depth = 0usize;
    for ch in css.chars() {
        match ch {
            '{' => {
                depth += 1;
                if depth > 1 {
                    // A nested block: the text gathered so far was an
                    // at-rule prelude, not a selector.
                    selector.push_str(&body);
                    body.clear();
                }
            }
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    rules.push((selector.trim().to_owned(), body.clone()));
                }
                selector.clear();
                body.clear();
            }
            _ if depth == 0 => selector.push(ch),
            _ => body.push(ch),
        }
    }
    rules
}

/// Comments are prose, not selectors: `/* ... §2.2.5 ... */` must not
/// be mistaken for a rule that paints `.5`.
fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some((head, tail)) = rest.split_once("/*") {
        out.push_str(head);
        rest = tail.split_once("*/").map_or("", |(_, after)| after);
    }
    out.push_str(rest);
    out
}

/// The class names mentioned by a selector, e.g. `.stage.verified .node`
/// yields `stage`, `verified`, `node`.
fn classes(selector: &str) -> Vec<String> {
    let mut found = Vec::new();
    let bytes: Vec<char> = selector.chars().collect();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == '.' {
            let start = index + 1;
            let mut end = start;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == '-') {
                end += 1;
            }
            // A CSS class cannot start with a digit; `.5rem` is a
            // length, not a selector.
            if end > start && bytes[start].is_ascii_alphabetic() {
                found.push(bytes[start..end].iter().collect::<String>());
            }
            index = end;
        } else {
            index += 1;
        }
    }
    found
}

/// AC4 — walk the stylesheet and prove that emerald and vermilion are
/// only ever spent on allowlisted verified/refusal state names.
#[test]
fn semantic_colors_are_reserved_for_verified_and_refusal_states() {
    let css = read("assets/app.css");
    let mut offences = Vec::new();
    let mut emerald_seen = BTreeSet::new();
    let mut vermilion_seen = BTreeSet::new();

    for (selector, body) in rules(&css) {
        // `:root` and the theme overrides *define* the tokens; they do
        // not spend them on a state.
        if selector.starts_with(":root") || selector.contains("[data-theme") {
            continue;
        }
        let emerald = body.contains("--emerald");
        let vermilion = body.contains("--verm");
        if !emerald && !vermilion {
            continue;
        }
        let (allowed, palette, seen) = if emerald {
            (
                EMERALD_STATES.as_slice(),
                "emerald",
                &mut emerald_seen as &mut BTreeSet<String>,
            )
        } else {
            (
                VERMILION_STATES.as_slice(),
                "vermilion",
                &mut vermilion_seen as &mut BTreeSet<String>,
            )
        };
        assert!(
            !(emerald && vermilion),
            "rule `{selector}` mixes both verdict palettes"
        );
        let names = classes(&selector);
        assert!(
            !names.is_empty(),
            "rule `{selector}` paints {palette} on an element with no class to justify it"
        );
        let mut justified = false;
        for name in names {
            if CARRIERS.contains(&name.as_str()) {
                continue;
            }
            if allowed.contains(&name.as_str()) {
                seen.insert(name);
                justified = true;
            } else {
                offences.push(format!("`{selector}` paints {palette} on `.{name}`"));
            }
        }
        let _ = justified;
    }

    assert!(
        offences.is_empty(),
        "semantic color leak — emerald is verified/pass only, vermilion is hold/refusal only:\n  {}",
        offences.join("\n  ")
    );
    // The allowlist is a contract, not a wish: every name on it must be
    // carried by a live rule, so a deleted state cannot leave a stale
    // licence behind.
    for state in EMERALD_STATES {
        assert!(
            emerald_seen.contains(state),
            "`.{state}` is allowlisted for emerald but no rule uses it"
        );
    }
    for state in VERMILION_STATES {
        assert!(
            vermilion_seen.contains(state),
            "`.{state}` is allowlisted for vermilion but no rule uses it"
        );
    }
}

/// Amber is the brand/attention color: it must stay off verdicts, and
/// the in-flight and your-move states must stay off the verdict
/// palettes (a slow pipeline is not a refused one).
#[test]
fn attention_states_are_amber_not_verdict_colored() {
    let css = read("assets/app.css");
    for state in ["working", "yourmove", "warn"] {
        let painted = rules(&css).into_iter().filter(|(selector, _)| {
            classes(selector).iter().any(|name| name == state)
                && selector.contains(".pill")
                && !selector.starts_with(":root")
        });
        let mut found = false;
        for (selector, body) in painted {
            found = true;
            assert!(
                !body.contains("--emerald") && !body.contains("--verm"),
                "`{selector}` gives the attention state `.{state}` a verdict color"
            );
            assert!(
                body.contains("--amber"),
                "`{selector}` should paint `.{state}` with the brand amber"
            );
        }
        assert!(found, "no rule styles the attention state `.{state}`");
    }
}

/// AC4 — terminal verdict stamps are the only elements rotated for
/// effect. The disclosure chevron's right-angle turn is a state affordance
/// (closed vs open), not a tilt; the lint keeps it pinned to exactly 90deg.
#[test]
fn terminal_stamps_are_the_only_tilted_elements() {
    let css = read("assets/app.css");
    let mut tilts = Vec::new();
    for (selector, body) in rules(&css) {
        for fragment in body.split("rotate(").skip(1) {
            let angle = fragment
                .split(')')
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned();
            let degrees: f32 = angle
                .trim_end_matches("deg")
                .parse()
                .unwrap_or_else(|_| panic!("`{selector}` rotates by an unreadable `{angle}`"));
            if degrees % 90.0 == 0.0 {
                assert!(
                    selector.contains(".chev"),
                    "`{selector}` turns an element that is not a disclosure chevron"
                );
            } else {
                tilts.push(selector.clone());
            }
        }
    }
    assert_eq!(
        tilts,
        vec![".stamp-merged, .stamp-rejected".to_owned()],
        "the terminal stamps must be the only tilted elements"
    );
}

/// Template-side half of the lint: no template may hand a verdict color
/// to an element that also declares itself an artifact (a role pill, a
/// plane tag, a sub-status line).
#[test]
fn templates_never_paint_artifacts_with_verdict_colors() {
    const ARTIFACTS: [&str; 5] = ["role", "plane-plan", "plane-exec", "sub", "mono"];
    let mut offences = Vec::new();
    for entry in fs::read_dir(crate_dir().join("templates")).expect("read templates") {
        let path = entry.expect("template entry").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("html") {
            continue;
        }
        let source = fs::read_to_string(&path).expect("read template");
        for attribute in source.split("class=\"").skip(1) {
            let Some(value) = attribute.split('"').next() else {
                continue;
            };
            let tokens: Vec<&str> = value.split_whitespace().collect();
            let artifact = tokens.iter().any(|token| ARTIFACTS.contains(token));
            let verdict = tokens
                .iter()
                .find(|token| EMERALD_STATES.contains(token) || VERMILION_STATES.contains(token));
            if let (true, Some(token)) = (artifact, verdict) {
                offences.push(format!(
                    "{}: `{value}` paints an artifact with `{token}`",
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("?")
                ));
            }
        }
    }
    assert!(
        offences.is_empty(),
        "artifacts must stay neutral:\n  {}",
        offences.join("\n  ")
    );
}

fn fixtures() -> Vec<(String, String)> {
    let dir = crate_dir().join("tests/fixtures-rendered");
    let mut pages: Vec<(String, String)> = fs::read_dir(&dir)
        .unwrap_or_else(|error| {
            panic!(
                "read {}: {error} — run the fixture tests first",
                dir.display()
            )
        })
        .map(|entry| {
            let path = entry.expect("fixture entry").path();
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_owned();
            (name, fs::read_to_string(&path).expect("read fixture"))
        })
        .filter(|(name, _)| name.ends_with(".html"))
        .collect();
    pages.sort_by(|left, right| left.0.cmp(&right.0));
    assert!(
        pages.len() >= 3,
        "the committed review artifact must carry the index, the empty your-move index and a run view"
    );
    pages
}

/// AC4, rendered: every colored pill on the committed review pages must
/// read as the state its color claims. Queue-depth pills keep their
/// `: N` counter, so the counter is stripped before the text is judged.
#[test]
fn rendered_pills_say_what_their_color_claims() {
    const EMERALD_TEXT: [&str; 5] = ["pass", "go", "verified", "merged", "accepted"];
    const VERMILION_TEXT: [&str; 9] = [
        "hold",
        "no-go",
        "escalated",
        "rejected",
        "refused",
        "abandoned",
        "unreadable",
        "failed",
        "superseded",
    ];
    for (name, page) in fixtures() {
        for chunk in page.split("class=\"pill ").skip(1) {
            let Some((classes, rest)) = chunk.split_once("\">") else {
                continue;
            };
            // A pill may lead with its state dot — skip the markup and
            // judge the words the operator actually reads.
            let mut rest = rest;
            while rest.starts_with('<') {
                let Some((_, after)) = rest.split_once('>') else {
                    break;
                };
                rest = after;
            }
            let Some(text) = rest.split('<').next() else {
                continue;
            };
            let text = text.trim();
            // Pills read `escalated: 3`, `HOLD · 2 defects` or
            // `Escalated — escalation gate`; judge the state word, not
            // the counter, the defect tally or the sub-status.
            let label = text
                .split([':', '·', '—'])
                .next()
                .unwrap_or(text)
                .trim()
                .to_lowercase();
            let label = label.as_str();
            for token in classes.split_whitespace() {
                if EMERALD_STATES.contains(&token) {
                    assert!(
                        EMERALD_TEXT.contains(&label),
                        "{name}: emerald pill reads `{text}`, which is not a verified state"
                    );
                }
                if VERMILION_STATES.contains(&token) {
                    assert!(
                        VERMILION_TEXT.contains(&label),
                        "{name}: vermilion pill reads `{text}`, which is not a refusal state"
                    );
                }
            }
        }
    }
}

/// AC6 — the rendered pages, the stylesheet and the script reach
/// nothing outside this binary. No CDN, no font host, no analytics, no
/// `@import`, no absolute URL of any kind.
#[test]
fn nothing_the_dashboard_serves_reaches_an_external_origin() {
    const FORBIDDEN: [&str; 6] = [
        "http://",
        "https://",
        "//fonts.",
        "url(http",
        "@import",
        "integrity=",
    ];
    let mut sources: Vec<(String, String)> = fixtures();
    for asset in ["assets/app.css", "assets/floor.js", "assets/live.js"] {
        sources.push((asset.to_owned(), read(asset)));
    }
    for entry in fs::read_dir(crate_dir().join("templates")).expect("read templates") {
        let path = entry.expect("template entry").path();
        if path.extension().and_then(|ext| ext.to_str()) == Some("html") {
            let name = format!("templates/{}", path.file_name().unwrap().to_string_lossy());
            sources.push((name, fs::read_to_string(&path).expect("read template")));
        }
    }
    for (name, body) in sources {
        for needle in FORBIDDEN {
            assert!(
                !body.contains(needle),
                "{name} reaches an external origin via `{needle}`"
            );
        }
    }
}

/// AC6 — the three OFL faces are self-hosted next to the binary, each
/// with the license text that lets us ship it.
#[test]
fn the_typefaces_are_self_hosted_with_their_licenses() {
    for family in ["inter", "jetbrains-mono", "space-grotesk"] {
        for file in [format!("{family}.woff2"), format!("{family}-OFL.txt")] {
            let path = crate_dir().join("assets/fonts").join(&file);
            let bytes = fs::metadata(&path)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
                .len();
            assert!(bytes > 0, "{file} is empty");
        }
    }
    let css = read("assets/app.css");
    assert_eq!(
        css.matches("@font-face").count(),
        3,
        "one @font-face per self-hosted family"
    );
    for family in ["inter", "jetbrains-mono", "space-grotesk"] {
        assert!(
            css.contains(&format!("/assets/fonts/{family}.woff2")),
            "{family} must be served from this binary"
        );
    }
    assert!(
        css.contains("local("),
        "each face keeps a local() fallback before the system stack"
    );
}

/// AC7 — the route contract. Every URL the previous dashboard answered
/// still exists, still as a GET; the three additions are static assets.
/// The dashboard-rethink MVP adds the three program-board routes
/// (`/board`, `/board.json`, `/assets/board.js`) — additive, GET-only.
/// The board-as-front-door change adds `/runs`: the legacy factory-floor
/// overview (with its `?queue=`/`?view=` contract) moved there, and `/`
/// now serves the program board — still one GET per URL, nothing removed.
#[test]
fn every_route_is_preserved_and_read_only() {
    let source = read("src/lib.rs");
    const ROUTES: [&str; 33] = [
        "\"/health\"",
        "\"/\"",
        "\"/api/overview\"",
        "\"/api/programs/{program_id}\"",
        "\"/api/runs/{request_id}\"",
        "\"/api/runs/{request_id}/transcript/{stage_id}\"",
        "\"/assets/workbench.css\"",
        "\"/assets/workbench.js\"",
        "\"/assets/js/format.js\"",
        "\"/assets/js/components.js\"",
        "\"/assets/js/api.js\"",
        "\"/assets/js/app.js\"",
        "\"/assets/js/containers.js\"",
        "\"/assets/js/dag.js\"",
        "\"/assets/js/detail.js\"",
        "\"/runs\"",
        "\"/runs/{request_id}\"",
        "\"/sessions/{request_id}\"",
        "\"/runs/{request_id}/stages/{stage_id}/transcript\"",
        "\"/runs/{request_id}/stages/{stage_name}/attempts/{attempt}\"",
        "\"/artifacts/{digest}\"",
        "\"/spend\"",
        "\"/ticket\"",
        "\"/progress.json\"",
        "\"/board\"",
        "\"/board.json\"",
        "\"/assets/board.js\"",
        "\"/assets/live.js\"",
        "\"/assets/app.css\"",
        "\"/assets/floor.js\"",
        "\"/assets/fonts/inter.woff2\"",
        "\"/assets/fonts/jetbrains-mono.woff2\"",
        "\"/assets/fonts/space-grotesk.woff2\"",
    ];
    let router = source
        .split_once("pub fn router(")
        .expect("router builder")
        .1;
    let router = router.split_once("\n}\n").expect("router body").0;
    for route in ROUTES {
        assert!(
            router.contains(route),
            "route {route} is missing from the router"
        );
    }
    assert_eq!(
        router.matches(".route(").count(),
        ROUTES.len(),
        "the router gained or lost a route"
    );
    for verb in [".post(", ".put(", ".patch(", ".delete(", "post(", "put("] {
        assert!(
            !router.contains(verb),
            "the dashboard must expose no mutation surface, found `{verb}`"
        );
    }
}

/// A parsed color: straight sRGB plus an alpha channel, so a token
/// declared as `rgba(...)` can be composited onto its surface before
/// its contrast is judged.
#[derive(Clone, Copy)]
struct Rgba {
    red: f64,
    green: f64,
    blue: f64,
    alpha: f64,
}

impl Rgba {
    fn parse(value: &str) -> Self {
        let value = value.trim();
        if let Some(hex) = value.strip_prefix('#') {
            let channel = |index: usize| {
                f64::from(
                    u8::from_str_radix(&hex[index..index + 2], 16)
                        .unwrap_or_else(|_| panic!("unreadable hex color `{value}`")),
                )
            };
            return Self {
                red: channel(0),
                green: channel(2),
                blue: channel(4),
                alpha: 1.0,
            };
        }
        let inner = value
            .trim_start_matches("rgba")
            .trim_start_matches("rgb")
            .trim_matches(|c| c == '(' || c == ')');
        let parts: Vec<f64> = inner
            .split(',')
            .map(|part| {
                part.trim()
                    .parse()
                    .unwrap_or_else(|_| panic!("unreadable color `{value}`"))
            })
            .collect();
        assert!(parts.len() >= 3, "unreadable color `{value}`");
        Self {
            red: parts[0],
            green: parts[1],
            blue: parts[2],
            alpha: parts.get(3).copied().unwrap_or(1.0),
        }
    }

    /// Flatten a translucent color onto what sits behind it.
    fn over(self, backdrop: Self) -> Self {
        let mix = |front: f64, back: f64| self.alpha.mul_add(front, (1.0 - self.alpha) * back);
        Self {
            red: mix(self.red, backdrop.red),
            green: mix(self.green, backdrop.green),
            blue: mix(self.blue, backdrop.blue),
            alpha: 1.0,
        }
    }

    /// WCAG 2.x relative luminance.
    fn luminance(self) -> f64 {
        let channel = |value: f64| {
            let value = value / 255.0;
            if value <= 0.039_28 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.0722f64.mul_add(
            channel(self.blue),
            0.2126f64.mul_add(channel(self.red), 0.7152 * channel(self.green)),
        )
    }
}

fn contrast(foreground: Rgba, background: Rgba) -> f64 {
    let foreground = foreground.over(background).luminance();
    let background = background.luminance();
    let (light, dark) = if foreground > background {
        (foreground, background)
    } else {
        (background, foreground)
    };
    (light + 0.05) / (dark + 0.05)
}

/// The custom properties declared by the block that follows `marker`.
fn theme_tokens(css: &str, marker: &str) -> Vec<(String, String)> {
    let block = css
        .split_once(marker)
        .unwrap_or_else(|| panic!("no token block for `{marker}`"))
        .1
        .split_once('}')
        .expect("token block end")
        .0;
    block
        .lines()
        .filter_map(|line| line.trim().strip_prefix("--"))
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| {
            (
                name.trim().to_owned(),
                value.trim().trim_end_matches(';').to_owned(),
            )
        })
        .collect()
}

/// AC9 — both token sets clear WCAG AA. Text tokens are held to 4.5:1
/// against every surface they are printed on; the semantic accents are
/// checked on their own tinted backgrounds (composited first, because
/// those tints are translucent), and the non-text accents that carry
/// meaning as shapes — dots, rules, the stamp border — are held to the
/// 3:1 non-text threshold.
#[test]
fn both_themes_clear_aa_contrast() {
    let css = read("assets/app.css");
    for (theme, marker) in [
        ("dark", ":root,\n:root[data-theme=\"dark\"] {"),
        ("light", ":root[data-theme=\"light\"] {"),
    ] {
        let tokens = theme_tokens(&css, marker);
        let token = |name: &str| {
            Rgba::parse(
                &tokens
                    .iter()
                    .find(|(key, _)| key == name)
                    .unwrap_or_else(|| panic!("{theme}: no --{name}"))
                    .1,
            )
        };
        let surfaces = ["bg", "surface", "elevated", "inset"];
        for surface in surfaces {
            for text in ["text", "text-2", "text-3"] {
                let ratio = contrast(token(text), token(surface));
                assert!(
                    ratio >= 4.5,
                    "{theme}: --{text} on --{surface} is {ratio:.2}:1, below AA 4.5:1"
                );
            }
        }
        // Semantic text, printed on its own tinted pill over a card.
        for (ink, tint) in [
            ("emerald", "emerald-bg"),
            ("verm", "verm-bg"),
            ("amber-text", "amber-bg"),
        ] {
            for surface in surfaces {
                let backdrop = token(tint).over(token(surface));
                let ratio = contrast(token(ink), backdrop);
                assert!(
                    ratio >= 4.5,
                    "{theme}: --{ink} on --{tint} over --{surface} is {ratio:.2}:1, below AA 4.5:1"
                );
            }
        }
        // Meaningful non-text: segment dots, stage nodes, the stamp's
        // rule — AA's 3:1 graphical threshold. Container hairlines
        // (`--border`, `--border-strong`) are deliberately excluded:
        // the mockup identifies cards by elevation and background, so
        // those rules are decoration, not information.
        // They are painted on cards, never directly on the page
        // backdrop, so `--surface` and `--elevated` are the honest
        // comparands.
        for accent in ["amber", "emerald", "verm"] {
            for surface in ["surface", "elevated"] {
                let ratio = contrast(token(accent), token(surface));
                assert!(
                    ratio >= 3.0,
                    "{theme}: --{accent} on --{surface} is {ratio:.2}:1, below the 3:1 non-text floor"
                );
            }
        }
        let ratio = contrast(token("term-text"), token("term-bg"));
        assert!(
            ratio >= 4.5,
            "{theme}: transcript text is {ratio:.2}:1, below AA 4.5:1"
        );
    }
    // The light set is declared twice on purpose — once for the
    // explicit choice, once for `prefers-color-scheme` with no choice
    // attached — and the two must stay identical.
    let explicit = theme_tokens(&css, ":root[data-theme=\"light\"] {");
    let preferred = theme_tokens(&css, ":root:not([data-theme]) {");
    assert_eq!(
        explicit, preferred,
        "the preferred-light and explicit-light token sets have drifted"
    );
}

/// Returns one committed review page by name, so a defect test can name
/// the surface it judges.
fn fixture(name: &str) -> String {
    fixtures()
        .into_iter()
        .find(|(page, _)| page == name)
        .unwrap_or_else(|| panic!("{name} is missing — run the fixture tests first"))
        .1
}

/// D1 — a run page tells one status story. The header carries exactly
/// one state badge (a pill or the MERGED stamp), and a stalled run
/// never also says "no action needed".
#[test]
fn a_run_page_states_exactly_one_status() {
    for page in ["run.html", "run-escalated.html", "run-rejected.html"] {
        let html = fixture(page);
        let badges = html.matches("run-state\"").count()
            + html.matches("stamp-merged\"").count()
            + html.matches("stamp-rejected\"").count();
        assert_eq!(
            badges, 1,
            "{page} renders {badges} status badges; the operator must be told one story"
        );
    }
    let stalled = fixture("run-escalated.html");
    assert!(
        stalled.contains("stalled, silent"),
        "the stalled generation's silence is stated"
    );
    assert!(
        !stalled.contains("no action needed"),
        "a stalled, escalated pipeline must never claim nothing is owed"
    );
    assert!(
        stalled.contains("Escalated — code</span>"),
        "the stopped generation outranks the queue's in-flight row"
    );
}

/// D2 — an escalated run names the gate, the iteration count and every
/// recorded defect verbatim, and the your-move command points at that
/// card rather than at the timeline.
#[test]
fn an_escalated_run_explains_what_it_is_waiting_on() {
    for page in ["run.html", "run-escalated.html", "run-rejected.html"] {
        let html = fixture(page);
        assert!(
            html.contains("id=\"escalation\""),
            "{page} has no escalation card"
        );
        assert!(html.contains("class=\"defect\""), "{page} names no defect");
        assert!(
            html.contains("Stopped at gate "),
            "{page} does not name the gate"
        );
        assert!(
            html.contains("<span>iterations <b>"),
            "{page} omits the iteration count"
        );
    }
    let linked = fixture("run.html");
    assert!(
        linked.contains("href=\"#escalation\">Open escalation detail →"),
        "the your-move link must open the escalation card"
    );
    assert!(
        !linked.contains("href=\"#timeline\">Open escalation detail →"),
        "the escalation affordance must not dump the operator in the timeline"
    );
}

/// D3 — a rejected run states the decision, its author and the
/// rationale the disposition points at.
#[test]
fn a_rejected_run_states_the_decision_and_its_rationale() {
    let html = fixture("run-rejected.html");
    assert!(html.contains("id=\"disposition\""), "no disposition card");
    assert!(html.contains("Recorded decision"));
    assert!(
        html.contains("<span>author <b>"),
        "the decision is unattributed"
    );
    assert!(
        html.contains("class=\"insp-artifact rationale\""),
        "the rationale body does not render"
    );
    assert!(
        html.contains("Open full rationale"),
        "the full rationale artifact is unreachable"
    );
    // The escalation the decision answered is still on the page, so the
    // operator sees what was rejected.
    assert!(html.contains("class=\"defect\""));
}

/// D4 — every clickable row reads as clickable: it is an anchor, it
/// carries the chevron the mockup's row grammar uses, and the
/// stylesheet gives it a hover state and link-colored text.
#[test]
fn clickable_rows_look_clickable() {
    let html = fixture("run.html");
    assert!(
        html.contains("<a class=\"trow\""),
        "transcript rows are not links"
    );
    let rows = html.matches("<a class=\"trow\"").count();
    let chevrons = html
        .matches("class=\"chev\" aria-hidden=\"true\">›")
        .count();
    assert!(
        chevrons >= rows,
        "{rows} transcript rows carry only {chevrons} chevrons"
    );
    assert!(
        !html.contains("<div class=\"trow\""),
        "a row that is not an anchor must not wear the row affordance"
    );
    let css = read("assets/app.css");
    assert!(css.contains("a.trow:hover"), "the row has no hover state");
    assert!(
        css.contains(".trow .stage-name") && css.contains("--amber-text"),
        "the actionable text is not link-colored"
    );
}

/// D5 — the ticket-shape advisory speaks plainly and keeps its pill.
#[test]
fn the_shape_advisory_speaks_plainly() {
    let html = fixture("run.html");
    assert!(
        html.contains("class=\"card shape-foot\""),
        "the advisory is not demoted"
    );
    assert!(
        html.contains("At intake the classifier suggested this ticket run as a single pipeline."),
        "the advisory does not read as a sentence"
    );
    assert!(html.contains("Advisory only"));
    assert!(
        html.contains("<span class=\"pill\">single-pipeline</span>"),
        "the advisory pill is gone"
    );
    for jargon in [
        "intake-time recommendation",
        "admission was not affected",
        "the operator decides,",
    ] {
        assert!(!html.contains(jargon), "committee-speak survives: {jargon}");
    }
}

/// Strips tags from a fragment so a lint can judge the words the
/// operator actually reads rather than the markup around them.
fn words(fragment: &str) -> String {
    let mut text = String::new();
    let mut inside = false;
    for ch in fragment.chars() {
        match ch {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside => text.push(ch),
            _ => {}
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// MAMBO-8-01 (D14b): true when every quotation a line opens is also
/// closed. The rendered page escapes a straight quote, so the entity
/// counts as the mark it stands for.
fn quotes_balanced(text: &str) -> bool {
    text.replace("&quot;", "\"")
        .chars()
        .filter(|ch| matches!(ch, '"' | '\u{201c}' | '\u{201d}'))
        .count()
        % 2
        == 0
}

/// MAMBO-8-01 (D12): true when a word is a full run identifier, the
/// shape no preview may ever show the operator.
fn is_a_uuid(word: &str) -> bool {
    let word = word.trim_matches(|ch: char| !ch.is_ascii_alphanumeric() && ch != '-');
    let groups: Vec<&str> = word.split('-').collect();
    groups.len() == 5
        && [8, 4, 4, 4, 12].iter().zip(&groups).all(|(width, group)| {
            group.len() == *width && group.chars().all(|ch| ch.is_ascii_hexdigit())
        })
}

/// MAMBO-8-01 (D12c): true when a word is a recorded identifier — a
/// UUID, a digest, or a long hex run — rather than a word the operator
/// reads. Lints use it to prove the panel quotes reasons, not machinery.
fn names_an_identifier(word: &str) -> bool {
    let word = word.trim_matches(|ch: char| !ch.is_ascii_alphanumeric() && ch != '-' && ch != ':');
    if word.to_ascii_lowercase().starts_with("sha256:") {
        return true;
    }
    let hex = |text: &str| !text.is_empty() && text.chars().all(|ch| ch.is_ascii_hexdigit());
    let groups: Vec<&str> = word.split('-').collect();
    if groups.len() == 5
        && [8, 4, 4, 4, 12]
            .iter()
            .zip(&groups)
            .all(|(width, group)| group.len() == *width && hex(group))
    {
        return true;
    }
    word.len() >= 7
        && hex(word)
        && word.chars().any(|ch| ch.is_ascii_digit())
        && word.chars().any(|ch| ch.is_ascii_alphabetic())
}

/// Drops the remainder of an opening tag, so a lint reads the element's
/// text rather than the attributes it was found by.
fn after_tag(fragment: &str) -> &str {
    fragment
        .split_once('>')
        .map(|(_, rest)| rest)
        .unwrap_or(fragment)
}

/// Returns the markup of every `<a class="row" …>` on an index page.
fn rows(html: &str) -> Vec<String> {
    html.split("<a class=\"row\"")
        .skip(1)
        .map(|rest| rest.split("</a>").next().unwrap_or_default().to_owned())
        .collect()
}

/// Reads `attribute="…"` out of a fragment.
fn attribute(fragment: &str, name: &str) -> String {
    let needle = format!("{name}=\"");
    let start = fragment
        .find(&needle)
        .unwrap_or_else(|| panic!("{name} is missing from {fragment}"))
        + needle.len();
    fragment[start..]
        .split('"')
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// D6 — the recorded decision comes from the disposition-bearing
/// evidence record, never from the run's live queue row. A pill that
/// names the current sub-status names no ruling at all.
#[test]
fn a_disposition_names_a_ruling_not_the_queue_row() {
    const RULINGS: [&str; 6] = ["accepted", "rejected", "accept", "reject", "abandoned", "—"];
    let mut seen = 0usize;
    for (page, html) in fixtures() {
        let Some(card) = html.split("id=\"disposition\"").nth(1) else {
            continue;
        };
        let card = card.split("</section>").next().unwrap_or(card);
        seen += 1;
        let pill = card
            .split("class=\"pill ")
            .nth(1)
            .unwrap_or_else(|| panic!("{page} renders a disposition with no decision pill"));
        let decision = words(
            pill.split('>')
                .skip(1)
                .collect::<Vec<_>>()
                .join(">")
                .as_str(),
        );
        let decision = decision.split_whitespace().next().unwrap_or_default();
        assert!(
            RULINGS.contains(&decision),
            "{page} renders the decision as `{decision}` — a ruling, or an honest dash, is owed"
        );
        // The run's live queue sub-status appears in the header badge;
        // it must never be the word the decision card offers.
        let badge = html
            .split("class=\"pill run-state")
            .nth(1)
            .map(|rest| words(after_tag(rest).split("</span>").next().unwrap_or_default()))
            .unwrap_or_default();
        for half in badge.split(" — ") {
            let half = half.trim().to_ascii_lowercase();
            if half.is_empty() || RULINGS.contains(&half.as_str()) {
                continue;
            }
            assert_ne!(
                decision, half,
                "{page} borrows the queue row `{half}` as its recorded decision"
            );
        }
    }
    assert!(
        seen >= 2,
        "the review artifact must carry both a rejected and a re-armed disposition"
    );
}

/// D7 — a state word is never said twice. "Rejected — rejected" is the
/// queue echoing itself; the two-part badge survives only when the
/// halves differ.
#[test]
fn a_state_badge_never_repeats_itself() {
    for (page, html) in fixtures() {
        for rest in html.split("class=\"pill run-state").skip(1) {
            let badge = words(after_tag(rest).split("</span>").next().unwrap_or_default());
            let Some((label, detail)) = badge.split_once(" — ") else {
                continue;
            };
            assert!(
                !label.trim().eq_ignore_ascii_case(detail.trim()),
                "{page} says `{badge}` — one word is enough"
            );
        }
    }
}

/// D8 — every index row carries its own identity: the ticket, the
/// per-ticket run ordinal and the plan's short id. No two rows may read
/// alike, however many runs a ticket has.
#[test]
fn every_index_row_names_which_run_it_is() {
    for (page, html) in fixtures() {
        if !page.starts_with("index") {
            continue;
        }
        let mut identities: Vec<String> = Vec::new();
        for row in rows(&html) {
            let id = row
                .split("class=\"id\"")
                .nth(1)
                .map(|rest| words(after_tag(rest).split("</span>").next().unwrap_or_default()))
                .unwrap_or_else(|| panic!("{page} renders a row with no identity line"));
            let parts: Vec<&str> = id.split(" · ").collect();
            assert_eq!(
                parts.len(),
                3,
                "{page} identity `{id}` is not `ticket · run N · short-id`"
            );
            let ordinal = parts[1].trim_start_matches("run ").trim();
            assert!(
                ordinal == "—" || ordinal.chars().all(|ch| ch.is_ascii_digit()),
                "{page} ordinal `{ordinal}` is neither a number nor an honest dash"
            );
            let short = parts[2];
            assert!(
                short.len() == 8 && short.chars().all(|ch| ch.is_ascii_hexdigit()),
                "{page} short id `{short}` is not the header's eight hex digits"
            );
            assert!(
                attribute(&row, "data-request-id").starts_with(short),
                "{page} short id `{short}` does not open its own run"
            );
            identities.push(id);
        }
        let mut unique = identities.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(
            unique.len(),
            identities.len(),
            "{page} renders rows the operator cannot tell apart: {identities:?}"
        );
        if page == "index.html" {
            let repeated = identities
                .iter()
                .filter(|id| id.starts_with("MAMBO-8-01 · "))
                .count();
            assert!(
                repeated >= 2,
                "the review artifact must show one ticket running twice, or D8 is untested"
            );
        }
    }
    for page in [
        "run.html",
        "run-escalated.html",
        "run-rejected.html",
        "run-rearmed.html",
    ] {
        let html = fixture(page);
        assert!(
            html.contains("run <b>"),
            "{page} does not echo the index's run ordinal"
        );
    }
}

/// D9 — an index row tells the same story as the run page behind it:
/// the reconciled state, not the raw queue row. The segmented counts
/// follow the rows they count.
#[test]
fn index_rows_and_their_counts_speak_the_reconciled_state() {
    for (page, html) in fixtures() {
        if !page.starts_with("index") {
            continue;
        }
        let mut tally: Vec<(&str, usize)> = vec![
            ("inflight", 0),
            ("yourmove", 0),
            ("merged", 0),
            ("terminal", 0),
        ];
        for row in rows(&html) {
            let state = attribute(&row, "data-state");
            let rendered = row
                .split("<span><span class=\"pill ")
                .nth(1)
                .map(|rest| {
                    words(
                        after_tag(rest)
                            .split("</span></span>")
                            .next()
                            .unwrap_or_default(),
                    )
                })
                .or_else(|| row.contains("stamp-merged").then(|| "MERGED".to_owned()))
                .or_else(|| {
                    row.contains("stamp-rejected")
                        .then(|| "REJECTED".to_owned())
                })
                .unwrap_or_else(|| panic!("{page} renders a row with no state"));
            let rendered = rendered.to_ascii_lowercase();
            let agrees = match state.as_str() {
                "inflight" => rendered.contains("working") || rendered.contains("ratification"),
                // A row the operator owns says why: it is escalated, or
                // it is waiting on ratification. "Working" is the
                // queue's word for a pipeline that owes nobody.
                "yourmove" => rendered.contains("escalated") || rendered.contains("ratification"),
                "merged" => rendered.contains("merged"),
                "terminal" => rendered.contains("rejected") || rendered.contains("abandoned"),
                other => panic!("{page} invents the row state `{other}`"),
            };
            assert!(
                agrees,
                "{page} files `{rendered}` under `{state}` — the row and the run page disagree"
            );
            for (key, count) in tally.iter_mut() {
                if *key == state {
                    *count += 1;
                }
            }
        }
        for (key, count) in tally {
            let label = match key {
                "inflight" => "In flight",
                "yourmove" => "Your move",
                "merged" => "Merged",
                _ => "Terminal",
            };
            let marker = format!("data-filter=\"{key}\"");
            let segment = html
                .split(&marker)
                .nth(1)
                .unwrap_or_else(|| panic!("{page} drops the {label} segment"));
            let rendered: usize =
                words(after_tag(segment).split("</a>").next().unwrap_or_default())
                    .trim_start_matches(label)
                    .trim()
                    .parse()
                    .unwrap_or_else(|error| panic!("{page} {label} count is unreadable: {error}"));
            assert_eq!(
                rendered, count,
                "{page} counts {rendered} {label} pipelines but renders {count}"
            );
        }
    }
}

/// D9 — the row state and the run page's badge are one implementation.
/// A second copy of the precedence would drift the moment either moved.
#[test]
fn the_row_state_is_not_a_second_implementation() {
    let source = read("src/lib.rs");
    let calls = source.matches("floor::reconcile_status(").count();
    assert!(
        calls >= 2,
        "the index must reconcile its rows through the run page's precedence"
    );
    assert!(
        source.contains("fn apply_status("),
        "the reconciled headline is not carried onto the row"
    );
}

/// D10 — the preview chevron is its own click target. It lives outside
/// the row's anchor, so opening a preview can never navigate, and the
/// row's own click-through is untouched.
#[test]
fn the_preview_chevron_is_not_part_of_the_row_link() {
    for (page, html) in fixtures() {
        if !page.starts_with("index") {
            continue;
        }
        for row in rows(&html) {
            assert!(
                !row.contains("prow-toggle") && !row.contains("<details"),
                "{page} puts the disclosure inside the row link — expanding would navigate"
            );
        }
        let wrappers = html.matches("<div class=\"prow\">").count();
        assert_eq!(
            wrappers,
            rows(&html).len(),
            "{page} does not give every row a preview"
        );
        assert_eq!(
            html.matches("<details class=\"prow-x\">").count(),
            wrappers,
            "{page} previews are not <details> — they would need scripting"
        );
        assert!(
            !html.contains("<details class=\"prow-x\" open"),
            "{page} opens a preview the operator did not ask for"
        );
    }
    let css = read("assets/app.css");
    assert!(
        css.contains(".prow-x > summary:hover"),
        "the preview chevron has no hover state"
    );
    assert!(
        css.contains("details[open].prow-x > summary .chev-x"),
        "the preview chevron does not turn when the panel opens"
    );
}

/// D10 — a preview answers for the state its row renders: an escalated
/// row quotes its defects, a disposed row states its ruling, and a
/// moving row states its stage without ever leaking transcript or build
/// output onto the index.
#[test]
fn every_preview_explains_the_state_its_row_shows() {
    const TRANSCRIPT_MARKERS: [&str; 4] = ["chunk", "t-raw-json", "transcript", "stdout"];
    let mut kinds: Vec<String> = Vec::new();
    // D11: the artifact must show both dispositions — one whose reason
    // the store holds, one whose reason it does not.
    let mut quoted_reasons = 0_usize;
    let mut quoted_nothing = 0_usize;
    for (page, html) in fixtures() {
        if !page.starts_with("index") {
            continue;
        }
        for wrapper in html.split("<div class=\"prow\">").skip(1) {
            let row = wrapper.split("</a>").next().unwrap_or_default().to_owned();
            let state = attribute(&row, "data-state");
            let state_pill = words(
                after_tag(
                    row.split("<span><span class=\"pill ")
                        .nth(1)
                        .unwrap_or_default(),
                )
                .split("</span></span>")
                .next()
                .unwrap_or_default(),
            )
            .to_ascii_lowercase();
            let panel = wrapper
                .split("data-preview=\"")
                .nth(1)
                .unwrap_or_else(|| panic!("{page} renders a row with no preview panel"));
            let kind = panel.split('"').next().unwrap_or_default().to_owned();
            let body = words(
                after_tag(panel)
                    .split("</details>")
                    .next()
                    .unwrap_or_default(),
            );
            let lower = body.to_ascii_lowercase();
            match kind.as_str() {
                "escalated" => {
                    assert!(
                        state == "yourmove" || state == "terminal",
                        "{page} previews an escalation on a `{state}` row"
                    );
                    assert!(
                        lower.contains("escalated at gate"),
                        "{page} escalation preview names no gate: {body}"
                    );
                    assert!(
                        lower.contains("defects"),
                        "{page} escalation preview counts no defects: {body}"
                    );
                    assert!(
                        body.contains("D1"),
                        "{page} escalation preview quotes no defect: {body}"
                    );
                }
                "disposed" => {
                    assert!(
                        lower.contains("author"),
                        "{page} disposed preview names no author (a dash is an answer): {body}"
                    );
                    // D11: the panel answers *why*, from the listing's
                    // own query. The quoted reason is the panel's lead;
                    // the pointer to the run is the fallback, and only
                    // when there is genuinely nothing to quote.
                    // D12: the title answers at a glance; a document
                    // with nothing further to say quotes nothing
                    // rather than padding the panel with a fragment.
                    let quoted_lines: Vec<String> = panel
                        .split("<ul class=\"prow-why\">")
                        .nth(1)
                        .map(|rest| rest.split("</ul>").next().unwrap_or_default())
                        .map(|list| {
                            list.split("<li>")
                                .skip(1)
                                .map(|item| words(item.split("</li>").next().unwrap_or_default()))
                                .collect()
                        })
                        .unwrap_or_default();
                    assert!(
                        quoted_lines.len() <= 1,
                        "{page} stacks fragments where the panel allows one reason: \
                         {quoted_lines:?}"
                    );
                    for line in &quoted_lines {
                        // D14a: a selected reason never ends on a
                        // promise the panel has no room to keep.
                        assert!(
                            !line.ends_with(':'),
                            "{page} quotes a label with nothing after it: {line}"
                        );
                        // D14b: a cut never leaves a quotation open.
                        assert!(
                            quotes_balanced(line),
                            "{page} cuts a quotation in half: {line}"
                        );
                        assert!(
                            line == "—" || line.split_whitespace().count() >= 3,
                            "{page} quotes a heading or a stub, not a reason: {line}"
                        );
                    }
                    let why = quoted_lines.join(" ");
                    let title = words(
                        panel
                            .split("<span class=\"prow-title\">")
                            .nth(1)
                            .unwrap_or_default()
                            .split("</span>")
                            .next()
                            .unwrap_or_default(),
                    );
                    // No preview carries a recorded identifier, title
                    // line included.
                    for word in format!("{title} {why}").split_whitespace() {
                        assert!(
                            !is_a_uuid(word),
                            "{page} shows an identifier where a reason belongs: {word}"
                        );
                    }
                    let pointer = lower.contains("open the run for the full rationale");
                    // D13b: a title taken from a document is held to
                    // the same substance gate as a reason — a bare
                    // heading never stands in the title slot.
                    if why != "—" {
                        assert!(
                            title.split_whitespace().count() >= 3,
                            "{page} titles a quoted rationale with a heading or a stub: {title}"
                        );
                        assert!(
                            !title.ends_with(':'),
                            "{page} titles a panel with a label and no content: {title}"
                        );
                        assert!(
                            quotes_balanced(&title),
                            "{page} cuts a quotation in half in its title: {title}"
                        );
                    }
                    if why.is_empty() {
                        // The title carried the answer on its own.
                        assert!(
                            title.split_whitespace().count() >= 3 && !pointer,
                            "{page} quotes nothing and its title does not answer either: {body}"
                        );
                        quoted_reasons += 1;
                    } else if why == "—" {
                        quoted_nothing += 1;
                        assert!(
                            pointer,
                            "{page} has no rationale to quote and does not say where it is: {body}"
                        );
                    } else {
                        quoted_reasons += 1;
                        assert!(
                            why.split_whitespace().count() >= 3,
                            "{page} disposed preview quotes no reason: {why}"
                        );
                        assert!(
                            !lower.contains("recorded decision"),
                            "{page} leads with a label instead of the recorded reason: {body}"
                        );
                        assert!(
                            !pointer,
                            "{page} answers the question and still sends the operator away: {body}"
                        );
                        // D12: the quote reads as prose — no leftover
                        // emphasis, no recorded identifier, no echo of
                        // the ruling the pill beside it already wears.
                        assert!(
                            !why.contains('*') && !why.contains('`'),
                            "{page} leaks markdown emphasis into the panel: {why}"
                        );
                        assert!(
                            !why.split_whitespace().any(names_an_identifier),
                            "{page} quotes machinery instead of a reason: {why}"
                        );
                        let ruling = words(
                            after_tag(
                                panel
                                    .split("<span class=\"pill ")
                                    .nth(1)
                                    .unwrap_or_default(),
                            )
                            .split("</span>")
                            .next()
                            .unwrap_or_default(),
                        )
                        .to_ascii_lowercase();
                        assert!(
                            !why.to_ascii_lowercase()
                                .contains(&format!("decision: {ruling}")),
                            "{page} says the ruling twice on one panel: {why}"
                        );
                    }
                }
                "working" => {
                    assert!(
                        lower.contains("stage") && lower.contains("liveness"),
                        "{page} working preview states neither stage nor liveness: {body}"
                    );
                    assert!(
                        !lower.contains("defect"),
                        "{page} working preview lists defects it has no evidence for: {body}"
                    );
                    // The preview opens on the row's own state word.
                    let opening = body
                        .split(" — ")
                        .next()
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    assert!(
                        state_pill.is_empty() || state_pill.starts_with(opening.trim()),
                        "{page} previews `{opening}` under a `{state_pill}` row"
                    );
                }
                "settled" => {}
                other => panic!("{page} invents the preview kind `{other}`"),
            }
            for marker in TRANSCRIPT_MARKERS {
                assert!(
                    !lower.contains(marker),
                    "{page} leaks {marker} content into a row preview: {body}"
                );
            }
            kinds.push(kind);
        }
    }
    for required in ["escalated", "disposed", "working"] {
        assert!(
            kinds.iter().any(|kind| kind == required),
            "the review artifact must show a {required} preview; it shows {kinds:?}"
        );
    }
    assert!(
        quoted_reasons > 0,
        "no disposed preview quotes its recorded reason: the listing query carries it"
    );
    assert!(
        quoted_nothing > 0,
        "no disposed preview exercises the missing-document case (a dash and the pointer)"
    );
}

// ---------------------------------------------------------------------------
// MAMBO-4755-01 — live-status projection contract
//
// The projections themselves (zombie-plan exclusion, slice parsing /
// mapping / rollup / spend, paused-item separation, running-now ordering)
// are deterministic unit scenarios in `src/api.rs` (`mod tests`), where the
// pure functions live. This half drives the *served* contract through the
// real router: the workbench mounts the operator sees, the text-safe DOM
// rendering and GET-only fetch discipline of the script that fills them,
// and the read-only method rejection on every projection route.
// ---------------------------------------------------------------------------

/// The production router over an unreachable lazy pool: a request that
/// answers below proves it never touched the database.
fn offline_router() -> Router {
    let pool = read_only_pool("postgres://dashboard_fidelity_probe@127.0.0.1:1/void")
        .expect("parseable database URL");
    router(DashboardState::new(pool))
}

async fn send(request: Request<Body>) -> (StatusCode, String) {
    let response = offline_router()
        .oneshot(request)
        .await
        .expect("router answers");
    let status = response.status();
    let body = to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("response body reads");
    (
        status,
        String::from_utf8(body.to_vec()).expect("utf-8 body"),
    )
}

async fn get(path: &str) -> (StatusCode, String) {
    send(
        Request::get(path)
            .body(Body::empty())
            .expect("request builds"),
    )
    .await
}

/// Every JavaScript asset the router serves: `/assets/workbench.js` plus each
/// `assets/js/*.js` module, fetched through the real router.
async fn served_workbench_js() -> Vec<(String, String)> {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut paths = vec!["/assets/workbench.js".to_owned()];
    let modules_dir = manifest_dir.join("assets/js");
    if modules_dir.is_dir() {
        let mut modules: Vec<_> = std::fs::read_dir(&modules_dir)
            .expect("read assets/js")
            .map(|entry| entry.expect("directory entry").path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("js"))
            .collect();
        modules.sort();
        for path in modules {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .expect("module file name");
            paths.push(format!("/assets/js/{name}"));
        }
    }
    let mut assets = Vec::new();
    for path in paths {
        let (status, body) = get(&path).await;
        assert_eq!(status, StatusCode::OK, "GET {path} must serve");
        assets.push((path, body));
    }
    assets
}

/// AC — the workbench page carries the stable mounts the Running-now rail
/// and the paused list render into, and its empty state is the exact
/// sentence the operator asked for. The page itself fails closed while the
/// database is unreachable, so the contract is read from the template the
/// binary embeds.
#[test]
fn the_workbench_template_carries_the_running_now_and_paused_mounts() {
    let html = read("templates/workbench.html");
    for mount in [
        "running-now",
        "running-now-empty",
        "running-now-list",
        "paused-items",
        "paused-toggle",
        "paused-list",
        "inspector-rollup",
        "inspector-slices",
        "inspector-detail",
    ] {
        assert!(
            html.contains(&format!("id=\"{mount}\"")),
            "workbench.html must provide the stable `{mount}` mount"
        );
    }
    assert!(
        html.contains("No active executions right now"),
        "the Running-now empty state text must be in the served page"
    );
}

/// AC — every served workbench ES module builds its DOM through text-safe
/// APIs: no markup-string sink anywhere in the module graph, the shared
/// builders cover the ticket/epic row, band, topbar, toggles, Expand button
/// and state blocks, and the format module parses inline backticks into
/// `<code>` nodes with textContent.
#[tokio::test]
async fn the_live_projections_render_through_text_safe_dom_apis() {
    let assets = served_workbench_js().await;
    let mut required_modules = [
        "/assets/js/format.js",
        "/assets/js/components.js",
        "/assets/js/api.js",
        "/assets/js/app.js",
        "/assets/js/containers.js",
        "/assets/js/dag.js",
        "/assets/js/detail.js",
    ]
    .to_vec();
    required_modules.sort();
    for module in required_modules {
        assert!(
            assets.iter().any(|(path, _)| path == module),
            "the workbench module graph must serve {module}"
        );
    }
    for (path, js) in &assets {
        if path.starts_with("/assets/js/") && path != "/assets/js/api.js" {
            assert!(
                js.contains("textContent"),
                "{path} must render API text through textContent"
            );
        }
    }
    for (path, js) in &assets {
        for forbidden in [
            "innerHTML",
            "outerHTML",
            "insertAdjacentHTML",
            "document.write",
        ] {
            assert!(
                !js.contains(forbidden),
                "{path} must build nodes with safe DOM APIs, not `{forbidden}`"
            );
        }
    }

    let components = assets
        .iter()
        .find(|(path, _)| path == "/assets/js/components.js")
        .map(|(_, js)| js.as_str())
        .expect("components.js serves");
    for builder in [
        "buildTopbar",
        "buildBand",
        "buildTicketRow",
        "buildEpicRow",
        "buildGlobalToggles",
        "buildExpandButton",
        "buildEmptyState",
        "buildIdleState",
        "buildErrorState",
    ] {
        assert!(
            components.contains(&format!("export function {builder}(")),
            "components.js must export the `{builder}` builder"
        );
    }
    assert!(
        components.contains("textContent"),
        "components.js must set API text through textContent"
    );
    assert!(
        components.contains("appendInlineCode"),
        "ticket and epic rows must render inline backticks through appendInlineCode"
    );
    assert!(
        components.contains("Expand ⤢"),
        "components.js must build the Expand ⤢ control"
    );
    assert!(
        components.contains("buildTicketIdentity") && components.contains("ticket-summary"),
        "ticket/epic rows must render ticket_summary beneath the ID"
    );

    let format = assets
        .iter()
        .find(|(path, _)| path == "/assets/js/format.js")
        .map(|(_, js)| js.as_str())
        .expect("format.js serves");
    for helper in [
        "appendInlineCode",
        "formatDuration",
        "formatCallCount",
        "toJsonl",
        "toCleanText",
    ] {
        assert!(
            format.contains(&format!("export function {helper}(")),
            "format.js must export the `{helper}` helper"
        );
    }
    assert!(
        format.contains("createElement('code')") && format.contains("textContent"),
        "appendInlineCode must build <code> nodes with textContent"
    );

    let entry = assets
        .iter()
        .find(|(path, _)| path == "/assets/workbench.js")
        .map(|(_, js)| js.as_str())
        .expect("workbench.js serves");
    assert!(
        entry.contains("import { bootstrap } from './js/app.js'"),
        "workbench.js must be the thin ES-module entry importing ./js/app.js"
    );
    assert!(
        entry.contains("bootstrap()") && entry.contains("DOMContentLoaded"),
        "workbench.js must call bootstrap() after DOM readiness"
    );
    assert!(
        !entry.contains("document.createElement"),
        "no monolithic renderer may remain in workbench.js"
    );

    let module_source = |path: &str| -> &str {
        assets
            .iter()
            .find(|(candidate, _)| candidate.as_str() == path)
            .map(|(_, js)| js.as_str())
            .unwrap_or_else(|| panic!("{path} must serve"))
    };
    let app = module_source("/assets/js/app.js");
    assert!(
        app.contains("export function bootstrap("),
        "app.js must export bootstrap"
    );
    assert!(
        app.contains("export function createLogReader("),
        "app.js must export the log-reader dialog factory"
    );
    assert!(
        app.contains("export function createStreamCoordinator("),
        "app.js must export the shared-stream coordinator"
    );
    let containers = module_source("/assets/js/containers.js");
    assert!(
        containers.contains("export function createContainersSurface("),
        "containers.js must export the containers surface"
    );
    let dag = module_source("/assets/js/dag.js");
    assert!(
        dag.contains("export function computeDagLayout(")
            && dag.contains("export function edgeBezier("),
        "dag.js must export the layout and bezier helpers"
    );
    let detail = module_source("/assets/js/detail.js");
    assert!(
        detail.contains("export function createDetailSurface(")
            && detail.contains("export function parseDurationSeconds(")
            && detail.contains("export function barWidthPercent("),
        "detail.js must export the detail surface and timeline duration helpers"
    );
}

/// AC — `workbench.js` composes the complete seven-module graph: every
/// relative import resolves to a served `/assets/js/*.js` module.
#[tokio::test]
async fn workbench_module_graph_is_complete_and_wired() {
    let assets = served_workbench_js().await;
    for name in [
        "api.js",
        "format.js",
        "components.js",
        "app.js",
        "containers.js",
        "dag.js",
        "detail.js",
    ] {
        assert!(
            assets
                .iter()
                .any(|(path, _)| path == &format!("/assets/js/{name}")),
            "module {name} must be served from /assets/js/"
        );
    }
    for (path, js) in &assets {
        let mut search = js.as_str();
        while let Some(index) = search.find("from './js/") {
            let rest = &search[index + "from './js/".len()..];
            let end = rest.find('\'').expect("import specifier closes");
            let target = format!("/assets/js/{}", &rest[..end]);
            assert!(
                assets.iter().any(|(candidate, _)| candidate == &target),
                "{path} imports {target} which the router does not serve"
            );
            search = &rest[end..];
        }
        let mut search = js.as_str();
        while let Some(index) = search.find("from './") {
            let rest = &search[index + "from './".len()..];
            let end = rest.find('\'').expect("import specifier closes");
            let specifier = &rest[..end];
            if !specifier.starts_with("js/") && !specifier.contains('/') {
                let target = format!("/assets/js/{specifier}");
                assert!(
                    assets.iter().any(|(candidate, _)| candidate == &target),
                    "{path} imports {target} which the router does not serve"
                );
            }
            search = &rest[end..];
        }
    }
}

/// AC — Overview is the calm three-band surface: Needs your move hidden at
/// zero, Running now, Recent work / All history; one solid amber primary
/// CTA; no KPI strip, bottom shortcut bar, or duplicate Running-now rows.
#[tokio::test]
async fn the_overview_surface_is_calm_three_bands_with_one_primary_cta() {
    let assets = served_workbench_js().await;
    let app = assets
        .iter()
        .find(|(path, _)| path == "/assets/js/app.js")
        .map(|(_, js)| js.as_str())
        .expect("app.js serves");
    for copy in [
        "Needs your move",
        "Running now",
        "Recent work / All history",
        "No active executions right now",
        "Watch live containers",
        "Copy CLI",
    ] {
        assert!(
            app.contains(copy),
            "the overview surface must carry `{copy}`"
        );
    }
    assert!(
        app.contains("buildBand(")
            && app.contains("buildTicketRow(")
            && app.contains("buildTicketIdentity("),
        "the overview must build its bands and rows through the safe DOM builders"
    );
    assert_eq!(
        app.matches("'primary-cta'").count(),
        1,
        "exactly one solid amber primary CTA is constructed in the overview"
    );
    assert!(
        app.contains("hidden: needs.length === 0"),
        "the Needs-your-move band must be hidden when it has zero rows"
    );
    assert!(
        app.contains("runningKeys") && app.contains("recentRunRows("),
        "Recent work must exclude the rows already shown in Running now"
    );
    for path in [
        "/assets/js/app.js",
        "/assets/js/containers.js",
        "/assets/js/dag.js",
        "/assets/js/detail.js",
    ] {
        let js = assets
            .iter()
            .find(|(candidate, _)| candidate.as_str() == path)
            .map(|(_, js)| js.as_str())
            .expect("module serves");
        assert!(
            !js.contains("kpi-grid") && !js.contains("kpi-card"),
            "{path} must not render a four-card KPI strip"
        );
        assert!(
            !js.contains("shortcut-bar") && !js.contains("keyboard-footer"),
            "{path} must not render a fixed bottom shortcut bar"
        );
    }
}

/// AC — the Containers surface is a two-column active grid with one-column
/// and calm idle states, global Clean/Raw JSONL and Following/Paused
/// toggles, surgical incremental DOM append from the shared `?after_seq=N`
/// stream, and Expand ⤢ triggers.
#[tokio::test]
async fn the_containers_surface_is_a_live_two_column_grid() {
    let assets = served_workbench_js().await;
    let containers = assets
        .iter()
        .find(|(path, _)| path == "/assets/js/containers.js")
        .map(|(_, js)| js.as_str())
        .expect("containers.js serves");
    assert!(
        containers.contains("repeat(2, minmax(0, 1fr))"),
        "two or more active containers render in a two-column grid"
    );
    assert!(
        containers.contains("minmax(0, 1fr)") && containers.contains("gridColumnTemplate"),
        "one active container collapses to a single column"
    );
    assert!(
        containers.contains("buildIdleState(")
            && containers.contains("No active containers right now"),
        "zero active containers render a calm idle line"
    );
    assert!(
        containers.contains("buildGlobalToggles(")
            && containers.contains("onModeChange")
            && containers.contains("onFollowingChange"),
        "containers must offer global Clean/Raw JSONL and Following/Paused toggles"
    );
    assert!(
        containers.contains("buildExpandButton("),
        "container cards must render the Expand ⤢ trigger"
    );
    assert!(
        containers.contains("after_seq"),
        "the containers surface must document its use of the ?after_seq=N cursor stream"
    );
    assert!(
        containers.contains("seq > previousSeq") && containers.contains("appendLineNodes("),
        "the surface must append only lines newer than the cursor without re-rendering"
    );
    assert!(
        containers.contains("stage_closed") && containers.contains("coordinator.follow("),
        "containers must subscribe to the shared stream and stop on stage_closed"
    );
    assert!(
        !containers.contains("setInterval(") && !containers.contains("runStageFetch"),
        "the surface must not own a second transcript poll"
    );
}

/// AC — the DAG surface snaps bezier edges to measured node left/right
/// center ports, keeps member IDs and footers single-line, routes node
/// clicks to Ticket Detail, and re-measures unconditionally on every resize.
#[tokio::test]
async fn the_dag_surface_snaps_edges_to_ports_and_remeasures_on_resize() {
    let assets = served_workbench_js().await;
    let dag = assets
        .iter()
        .find(|(path, _)| path == "/assets/js/dag.js")
        .map(|(_, js)| js.as_str())
        .expect("dag.js serves");
    assert!(
        dag.contains("document.createElementNS(") && dag.contains("'path'"),
        "edges must be built as SVG path nodes"
    );
    assert!(
        dag.contains("edgeBezier(") && dag.contains("getBoundingClientRect("),
        "edge curves must be computed from measured node boxes"
    );
    assert!(
        dag.contains("right: rect.right - canvasRect.left")
            && dag.contains("left: rect.left - canvasRect.left")
            && dag.contains("rect.height / 2"),
        "ports must snap to the node right/left center"
    );
    assert!(
        dag.contains("id.style.whiteSpace = 'nowrap'")
            && dag.contains("foot.style.whiteSpace = 'nowrap'"),
        "member_id and footer must remain single-line"
    );
    assert!(
        dag.contains("#/tickets/") && dag.contains("navigate(routeFor(target))"),
        "node clicks must route to full-width Ticket Detail"
    );
    let resize_start = dag
        .find("resizeHandler = () => {")
        .expect("dag.js must install a resize handler");
    let resize_body = &dag[resize_start..resize_start + 160];
    assert!(
        resize_body.contains("measureEdges();"),
        "resize must re-measure node ports: {resize_body}"
    );
    assert!(
        dag.contains("window.addEventListener('resize', resizeHandler)"),
        "the resize handler must be bound to the window"
    );
    assert!(
        dag.contains("export function computeDagLayout("),
        "the DAG layout must be a shared pure helper"
    );
}

/// AC — Ticket Detail is the full-width two-column surface with a four
/// column slice grid, clickable proportional Stage Timeline, real durations
/// or an em dash, proper call pluralization, sticky Stage Log and Run
/// Provenance, and no emoji.
#[tokio::test]
async fn the_detail_surface_is_full_width_with_a_proportional_timeline() {
    let assets = served_workbench_js().await;
    let detail = assets
        .iter()
        .find(|(path, _)| path == "/assets/js/detail.js")
        .map(|(_, js)| js.as_str())
        .expect("detail.js serves");
    assert!(
        detail.contains("SLICE_GRID_COLUMNS = '82px minmax(0, 1fr) 98px 118px'"),
        "the planned slices must use the fixed four-column grid"
    );
    assert!(
        detail.contains("gridTemplateColumns = SLICE_GRID_COLUMNS"),
        "slice rows must apply the four-column grid"
    );
    assert!(
        detail.contains("ticket-detail") && detail.contains("detail-rail"),
        "detail must render the full-width two-column layout with a sticky rail"
    );
    assert!(
        detail.contains("Stage Timeline"),
        "the left column must carry the Stage Timeline"
    );
    assert!(
        detail.contains("formatCallCount(") && detail.contains("formatDuration("),
        "stage rows must use the shared duration and call-count formatters"
    );
    assert!(
        detail.contains("barWidthPercent(") && detail.contains("style.width = `${pct}%`"),
        "timeline bars must be proportional to stage duration"
    );
    assert!(
        detail.contains("addEventListener('click', () => selectStage(stage))"),
        "every stage row must be clickable to load its log"
    );
    assert!(
        detail.contains("'Stage Log'") && detail.contains("'Run Provenance'"),
        "the sticky rail must carry Stage Log and Run Provenance"
    );
    assert!(
        detail.contains("PRESERVED_SUMMARY_NOTICE")
            && detail.contains("permanent summary preserved"),
        "missing transcripts must render the calm preserved-summary notice"
    );
    for ch in detail.chars() {
        let code = ch as u32;
        assert!(
            !(0x1F000..=0x1FAFF).contains(&code),
            "detail surface must not contain emoji U+{code:04X}"
        );
    }
}

/// AC — the log reader is a native `<dialog class="console-modal"
/// closedby="any">` with live filter, Clean/Raw JSONL, dialog-local
/// Following/Paused, Copy log, Esc close, and a pointerdown/pointerup
/// light-dismiss fallback.
#[tokio::test]
async fn the_log_reader_is_a_native_full_screen_dialog_with_live_controls() {
    let assets = served_workbench_js().await;
    let app = assets
        .iter()
        .find(|(path, _)| path == "/assets/js/app.js")
        .map(|(_, js)| js.as_str())
        .expect("app.js serves");
    assert!(
        app.contains("document.createElement('dialog')")
            && app.contains("dialog.className = 'console-modal'")
            && app.contains("dialog.setAttribute('closedby', 'any')"),
        "the log reader must be a native console-modal dialog with closedby=any"
    );
    assert!(
        app.contains("showModal"),
        "the log reader must open as a native modal"
    );
    for copy in [
        "Filter lines...",
        "Copy log",
        "Close (Esc)",
        "Clean",
        "Raw JSONL",
        "Following",
        "Paused",
    ] {
        assert!(
            app.contains(copy) || assets.iter().any(|(_, js)| js.contains(copy)),
            "the log reader must expose `{copy}`"
        );
    }
    assert!(
        app.contains("filterInput.addEventListener('input'"),
        "typing in Filter lines must update the log live"
    );
    assert!(
        app.contains("buildGlobalToggles(")
            && app.contains("onFollowingChange")
            && app.contains("coordinator.setOwnerFollowing(ownerId, session.following)"),
        "the dialog must keep its own Following/Paused state"
    );
    assert!(
        app.contains("dialog.addEventListener('cancel'") && app.contains("event.key === 'Escape'"),
        "Esc must close the log reader"
    );
    assert!(
        app.contains("dialog.addEventListener('pointerdown'")
            && app.contains("dialog.addEventListener('pointerup'")
            && app.contains("pointInsideDialog("),
        "light dismiss must use a pointerdown/pointerup fallback"
    );
    assert!(
        app.contains("coordinator.release(ownerId)"),
        "closing the dialog must release only the dialog subscriber"
    );
    let css = read("assets/workbench.css");
    for needle in [
        "width: min(1480px, 96vw)",
        "height: 92dvh",
        "overscroll-behavior: contain",
        "flex-direction: column",
    ] {
        assert!(css.contains(needle), "console-modal must carry `{needle}`");
    }
}

/// AC — polling and stop rules: Overview every 5s, per-stage tails every
/// 2s only while the stage is open and the document visible; one shared
/// stream per stage; at least one follower keeps the transport polling
/// while toggles remain independent.
#[tokio::test]
async fn polling_and_following_rules_share_streams_without_hidden_tails() {
    let assets = served_workbench_js().await;
    let api = assets
        .iter()
        .find(|(path, _)| path == "/assets/js/api.js")
        .map(|(_, js)| js.as_str())
        .expect("api.js serves");
    assert!(
        api.contains("OVERVIEW_POLL_MS = 5000") && api.contains("TRANSCRIPT_POLL_MS = 2000"),
        "the shared transport must poll overview at 5s and transcript tails at 2s"
    );
    assert!(
        api.contains("visibilityState")
            && api.contains("stage_closed")
            && api.contains("after_seq="),
        "the transport must pause when hidden and stop on stage_closed"
    );
    let app = assets
        .iter()
        .find(|(path, _)| path == "/assets/js/app.js")
        .map(|(_, js)| js.as_str())
        .expect("app.js serves");
    assert!(
        app.contains("startOverviewPolling(")
            && app.contains("subscribeStage,")
            && app.contains("setFollowing as setStageFollowing"),
        "app bootstrap must wire api.js polling to the surfaces"
    );
    assert!(
        app.contains("document.addEventListener('visibilitychange'")
            && app.contains("pauseAll()")
            && app.contains("resumeAll()"),
        "app bootstrap must handle document visibility"
    );
    assert!(
        app.contains("setFollow(entry.stageId, anyFollowing(entry))"),
        "the transport must poll while at least one subscriber follows"
    );
    assert!(
        app.contains("owner.following = Boolean(following)"),
        "changing one follower must not mutate another follower's state"
    );
    assert!(
        app.contains("follow(ownerId") && app.contains("coordinator.release(ownerId)"),
        "the dialog subscribes to the shared stream and releases only its subscriber"
    );
    for path in [
        "/assets/js/containers.js",
        "/assets/js/dag.js",
        "/assets/js/detail.js",
    ] {
        let js = assets
            .iter()
            .find(|(candidate, _)| candidate.as_str() == path)
            .map(|(_, js)| js.as_str())
            .expect("module serves");
        assert!(
            !js.contains("setInterval("),
            "{path} must not create its own polling timer"
        );
    }
}

/// AC — the workbench is read-only at the client boundary too: every fetch
/// is a plain GET against a validated same-origin `/api/` path, issued only
/// by api.js, and no module carries a write-method token.
#[tokio::test]
async fn the_workbench_script_only_issues_get_fetches() {
    let assets = served_workbench_js().await;
    let mut total_fetches = 0usize;
    for (path, js) in &assets {
        for forbidden in [
            "method:", "body:", "headers:", "POST", "PUT", "PATCH", "DELETE",
        ] {
            assert!(
                !js.contains(forbidden),
                "{path} must not send `{forbidden}` — the dashboard is GET-only"
            );
        }
        let fetches = js.matches("fetch(").count();
        total_fetches += fetches;
        if path == "/assets/js/api.js" {
            assert!(fetches > 0, "api.js must own the GET transport");
            assert!(
                js.contains("url.startsWith('/api/')"),
                "getJson must validate that every fetch target is a same-origin /api/ path"
            );
            assert!(
                js.contains("fetch(url, { signal: controller.signal })"),
                "the only fetch call must be the plain-GET request with an abort signal"
            );
        } else {
            assert_eq!(
                fetches, 0,
                "{path} must route network access through api.js"
            );
        }
    }
    assert!(
        total_fetches > 0,
        "the script still polls its read endpoints"
    );
}

/// AC — routes remain GET-only. Every projection route (and both served
/// assets) rejects the mutation verbs with 405, and the GET forms are
/// still routed.
#[tokio::test]
async fn every_projection_route_rejects_mutation_methods() {
    let run_id = "0193c9e4-7f3a-7000-8000-0123456789ab";
    let paths = [
        "/".to_owned(),
        "/api/overview".to_owned(),
        format!("/api/programs/{run_id}"),
        format!("/api/runs/{run_id}"),
        format!("/api/runs/{run_id}/transcript/stage-1"),
        "/assets/workbench.js".to_owned(),
        "/assets/workbench.css".to_owned(),
        "/assets/js/app.js".to_owned(),
        "/assets/js/containers.js".to_owned(),
        "/assets/js/dag.js".to_owned(),
        "/assets/js/detail.js".to_owned(),
    ];
    for path in &paths {
        for method in ["POST", "PUT", "PATCH", "DELETE"] {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .body(Body::empty())
                .expect("request builds");
            let (status, _) = send(request).await;
            assert_eq!(
                status,
                StatusCode::METHOD_NOT_ALLOWED,
                "{method} {path} must be rejected"
            );
        }
    }
    // The GET forms stay routed. The data routes fail closed while the
    // database is unreachable (and each such probe would pay a pool acquire
    // timeout), so the static assets — the contract this ticket adds —
    // carry the positive half here; the route table's GET registrations are
    // held by `every_route_is_preserved_and_read_only` above.
    for path in ["/assets/workbench.js", "/assets/workbench.css", "/health"] {
        let (status, _) = get(path).await;
        assert_eq!(status, StatusCode::OK, "GET {path} must stay routed");
    }
}

// ---------------------------------------------------------------------------
// MAMBO-8163-03-FIDELITY — asset-route, sink-ban, and mount/copy contracts
//
// The workbench UI is served entirely from the binary: the ES-module entry
// and its seven modules are embedded GET-only asset routes, the renderers
// build DOM through text-safe APIs, and the shell carries the stable mounts
// and copy those modules render into. These tests hold the served contract
// to the module graph the COREMODULES/SURFACES slices introduced.
// ---------------------------------------------------------------------------

/// Every `/assets/...` route registered in the production router, extracted
/// from the router source so a newly added asset route is covered without a
/// hand-maintained list drifting. Sorted and deduplicated.
fn registered_asset_routes() -> Vec<String> {
    let source = read("src/lib.rs");
    let router = source
        .split_once("pub fn router(")
        .expect("router builder")
        .1;
    let router = router.split_once("\n}\n").expect("router body").0;
    let mut routes = Vec::new();
    let mut rest = router;
    while let Some(index) = rest.find(".route(") {
        let after = &rest[index + ".route(".len()..];
        let trimmed = after.trim_start();
        if let Some(literal) = trimmed.strip_prefix('"')
            && literal.starts_with("/assets/")
        {
            let end = literal.find('"').expect("asset route literal closes");
            routes.push(literal[..end].to_owned());
        }
        rest = after;
    }
    routes.sort();
    routes.dedup();
    routes
}

/// Sends a request through the production router and returns the status and
/// raw body bytes (binary assets such as fonts are not UTF-8).
async fn send_bytes(request: Request<Body>) -> (StatusCode, Vec<u8>) {
    let response = offline_router()
        .oneshot(request)
        .await
        .expect("router answers");
    let status = response.status();
    let body = to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("response body reads");
    (status, body.to_vec())
}

/// MAMBO-8163-03-FIDELITY (asset-route-test): every asset route the router
/// registers answers GET with HTTP 200 and rejects every write method.
#[tokio::test]
async fn every_asset_route_serves_http_200_and_rejects_write_methods() {
    let routes = registered_asset_routes();
    for expected in [
        "/assets/workbench.css",
        "/assets/workbench.js",
        "/assets/js/format.js",
        "/assets/js/components.js",
        "/assets/js/api.js",
        "/assets/js/app.js",
        "/assets/js/containers.js",
        "/assets/js/dag.js",
        "/assets/js/detail.js",
        "/assets/live.js",
        "/assets/board.js",
        "/assets/app.css",
        "/assets/floor.js",
        "/assets/fonts/inter.woff2",
        "/assets/fonts/jetbrains-mono.woff2",
        "/assets/fonts/space-grotesk.woff2",
    ] {
        assert!(
            routes.iter().any(|route| route.as_str() == expected),
            "asset route {expected} must be registered in the router"
        );
    }
    // Every JavaScript asset on disk must have a route, so a new module
    // cannot join the graph without being served.
    let mut js_assets = vec!["/assets/workbench.js".to_owned()];
    let mut modules: Vec<_> = fs::read_dir(crate_dir().join("assets/js"))
        .expect("read assets/js")
        .map(|entry| entry.expect("directory entry").path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("js"))
        .collect();
    modules.sort();
    for path in modules {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("module file name");
        js_assets.push(format!("/assets/js/{name}"));
    }
    for path in &js_assets {
        assert!(
            routes.iter().any(|route| route.as_str() == path.as_str()),
            "JavaScript asset {path} must have a GET route"
        );
    }

    for route in &routes {
        let (status, body) = send_bytes(
            Request::get(route)
                .body(Body::empty())
                .expect("request builds"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "GET {route} must return 200");
        assert!(
            !body.is_empty(),
            "GET {route} must serve its embedded bytes"
        );
        for method in ["POST", "PUT", "PATCH", "DELETE"] {
            let request = Request::builder()
                .method(method)
                .uri(route)
                .body(Body::empty())
                .expect("request builds");
            let (status, _) = send_bytes(request).await;
            assert_eq!(
                status,
                StatusCode::METHOD_NOT_ALLOWED,
                "{method} {route} must return a non-2xx rejection"
            );
        }
    }
}

/// Markup-string sinks banned from every API-driven renderer.
const FORBIDDEN_MARKUP_SINKS: [&str; 4] = [
    "innerHTML",
    "outerHTML",
    "insertAdjacentHTML",
    "document.write",
];

/// Returns the first banned markup-string sink present in `contents`.
fn forbidden_markup_sink(contents: &str) -> Option<&'static str> {
    FORBIDDEN_MARKUP_SINKS
        .iter()
        .copied()
        .find(|sink| contents.contains(*sink))
}

/// The API-driven renderers: the workbench ES-module entry plus every
/// module under `assets/js/`. The legacy scripts are outside this set for
/// a reason: `floor.js` is a server-rendered progressive-enhancement layer
/// with no network calls, and `live.js`/`board.js` re-fetch and swap
/// server-rendered pages rather than rendering API payloads into the DOM.
fn api_driven_renderers() -> Vec<PathBuf> {
    let mut renderers = vec![crate_dir().join("assets/workbench.js")];
    let mut modules: Vec<_> = fs::read_dir(crate_dir().join("assets/js"))
        .expect("read assets/js")
        .map(|entry| entry.expect("directory entry").path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("js"))
        .collect();
    modules.sort();
    renderers.extend(modules);
    renderers
}

/// MAMBO-8163-03-FIDELITY (sink-ban-test): no API-driven renderer may
/// contain a markup-string sink; every DOM node is built with
/// `createElement`/`textContent`.
#[test]
fn api_driven_renderers_contain_no_markup_string_sinks() {
    let renderers = api_driven_renderers();
    assert!(
        renderers.len() >= 8,
        "the scan must cover the entry and seven modules, found {}",
        renderers.len()
    );
    for required in [
        "workbench.js",
        "api.js",
        "format.js",
        "components.js",
        "app.js",
        "containers.js",
        "dag.js",
        "detail.js",
    ] {
        assert!(
            renderers
                .iter()
                .any(|path| { path.file_name().and_then(|name| name.to_str()) == Some(required) }),
            "the sink scan must cover {required}"
        );
    }
    let mut offences = Vec::new();
    for path in &renderers {
        let contents = fs::read_to_string(path)
            .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
        if let Some(sink) = forbidden_markup_sink(&contents) {
            offences.push(format!("{}: contains `{sink}`", path.display()));
        }
    }
    assert!(
        offences.is_empty(),
        "markup-string sinks in API-driven renderers:\n{}",
        offences.join("\n")
    );
}

/// The sink scanner flags each banned token and admits the text-safe API.
#[test]
fn markup_sink_scan_flags_each_forbidden_sink() {
    for sink in FORBIDDEN_MARKUP_SINKS {
        let fixture = format!("node.{sink} = value;");
        assert_eq!(
            forbidden_markup_sink(&fixture),
            Some(sink),
            "the scan must flag `{sink}`"
        );
    }
    assert_eq!(
        forbidden_markup_sink("node.textContent = value;"),
        None,
        "textContent is the safe API and must not be flagged"
    );
}

/// MAMBO-8163-03-FIDELITY (mount-and-copy-test): the workbench shell loads
/// the ES-module entry and carries the stable mounts and required copy the
/// module graph renders into.
#[test]
fn workbench_module_mount_and_required_copy_reflect_the_module_entry() {
    let html = read("templates/workbench.html");
    assert!(
        html.contains("<script type=\"module\" src=\"/assets/workbench.js\"></script>"),
        "workbench.html must load /assets/workbench.js as an ES module"
    );
    assert!(
        !html.contains("<script src=\"/assets/workbench.js\""),
        "the legacy non-module script tag must be gone"
    );
    assert!(
        html.contains("<link rel=\"stylesheet\" href=\"/assets/workbench.css\">"),
        "workbench.html must keep the Cleanroom stylesheet link"
    );
    for mount in [
        "app",
        "brand-home",
        "breadcrumbs",
        "live-pill",
        "live-label",
        "theme-toggle",
        "running-now",
        "running-now-count",
        "running-now-empty",
        "running-now-list",
        "paused-items",
        "paused-toggle",
        "paused-list",
        "inspector-dialog",
        "inspector-body",
        "inspector-rollup",
        "inspector-slices",
        "inspector-detail",
        "toast",
    ] {
        assert!(
            html.contains(&format!("id=\"{mount}\"")),
            "workbench.html must provide the stable `{mount}` mount"
        );
    }
    for copy in [
        "MAMBO · Pipeline Workbench",
        "Running now",
        "No active executions right now",
        "Loading pipeline hierarchy…",
        "Show paused (0)",
        "Loading run details…",
    ] {
        assert!(
            html.contains(copy),
            "workbench.html must carry the required copy `{copy}`"
        );
    }

    let entry = read("assets/workbench.js");
    assert!(
        entry.contains("import { bootstrap } from './js/app.js'"),
        "workbench.js must be the thin ES-module entry importing ./js/app.js"
    );
    assert!(
        entry.contains("bootstrap()") && entry.contains("DOMContentLoaded"),
        "workbench.js must call bootstrap() after DOM readiness"
    );
    assert!(
        !entry.contains("document.createElement"),
        "no monolithic renderer may remain in workbench.js"
    );
    for module in [
        "api.js",
        "format.js",
        "components.js",
        "app.js",
        "containers.js",
        "dag.js",
        "detail.js",
    ] {
        assert!(
            crate_dir().join("assets/js").join(module).is_file(),
            "the module entry graph must include assets/js/{module}"
        );
    }
}
