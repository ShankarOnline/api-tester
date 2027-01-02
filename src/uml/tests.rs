//! Tests of the diagrams: one made-up run with a bit of everything in it
//! (sign-in, saved values, a webhook, repeats, an error, OAuth 2, secrets
//! in every place one can hide), written in every format and compared
//! with the files kept in `tests/uml/golden`.
//!
//! When a change to the diagrams is meant, write the files again with
//!
//! ```sh
//! UML_BLESS=1 cargo test uml
//! ```
//!
//! and read the diff before committing it.

use std::collections::HashSet;
use std::path::PathBuf;

use super::*;
use crate::openapi::SeenWebhook;
use crate::runner::{FileRun, Outcome, Tally, TestResult};

/// The secrets the made-up run carries. None may reach a diagram.
const SECRETS: &[&str] = &[
    "hunter2secret",
    "tok_abcdef123456",
    "oauthTOKEN123",
    "k3y-s3cr3t-v4lue",
    "AAH8kqLongSecretTokenValue99",
    "made-up-signature",
    "sid=abc123def",
    "abc123def",
    "urlpassw0rd",
    "whsec_topsecret",
];

fn seen(name: &str, template: &str, method: &str, url: &str, status: u16, body: &str) -> Seen {
    Seen {
        name: name.into(),
        template: template.into(),
        method: method.into(),
        url: url.into(),
        request_headers: vec![],
        request_body: None,
        status,
        response_headers: vec![("content-type".into(), "application/json".into())],
        response_body: body.into(),
        webhook: None,
        flow: Flow::default(),
    }
}

fn passed(index: usize, seen: Seen) -> TestResult {
    TestResult {
        index,
        name: seen.name.clone(),
        outcome: Outcome::Passed { ms: 3 },
        logs: vec![],
        seen: Some(Box::new(seen)),
    }
}

fn run_of(files: Vec<FileRun>) -> Run {
    let passed = files.iter().map(|f| f.results.len()).sum();
    Run {
        tally: Tally {
            passed,
            failed: 0,
            skipped: 0,
        },
        files,
        started: 0,
        ms: 0,
    }
}

fn file(path: &str, results: Vec<Seen>) -> FileRun {
    FileRun {
        path: path.into(),
        notes: vec![],
        results: results
            .into_iter()
            .enumerate()
            .map(|(i, s)| passed(i, s))
            .collect(),
    }
}

fn bearer() -> Vec<(String, String)> {
    vec![
        ("Authorization".into(), "Bearer tok_abcdef123456".into()),
        ("Content-Type".into(), "application/json".into()),
    ]
}

/// A run of a small shop's API with one of everything.
fn shop() -> Run {
    let order = r#"{"id":501,"status":"pending","customer":{"name":"Ada","email":"ada@example.com"},"items":[{"tea_id":1,"grams":100}],"created":"2027-01-01T10:00:00Z"}"#;

    let mut login = seen(
        "auth.toml / Log in",
        "/login",
        "POST",
        "http://api.test/login",
        200,
        r#"{"access_token":"tok_abcdef123456","expires_in":3600}"#,
    );
    login.request_body = Some(r#"{"username":"ada","password":"hunter2secret"}"#.into());
    login.response_headers.push((
        "set-cookie".into(),
        "sid=abc123def; Path=/; HttpOnly".into(),
    ));
    login.flow.saves = vec!["token".into()];

    let mut place = seen(
        "orders/orders.toml / Place an order",
        "/orders",
        "POST",
        "http://api.test/orders",
        201,
        order,
    );
    place.request_headers = bearer();
    place.request_body = Some(
        r#"{"tea_id":1,"grams":100,"customer":{"name":"Ada","email":"ada@example.com"}}"#.into(),
    );
    place.flow.uses = vec!["base_url".into(), "token".into()];
    place.flow.saves = vec!["order_id".into()];
    place.webhook = Some(SeenWebhook {
        method: "POST".into(),
        path: "/hooks/orders?attempt=1".into(),
        headers: vec![("x-shop-signature".into(), "t=1,v1=made-up-signature".into())],
        body: r#"{"type":"order.created","order":{"id":501},"secret":"whsec_topsecret"}"#.into(),
    });

    let mut get = seen(
        "orders/orders.toml / Get the order",
        "/orders/{{order_id}}",
        "GET",
        "http://api.test/orders/501",
        200,
        r#"{"id":501,"status":"paid","customer":{"name":"Ada","email":"ada@example.com"},"items":[{"tea_id":1,"grams":100}],"note":null}"#,
    );
    get.request_headers = bearer();
    get.flow.uses = vec!["base_url".into(), "order_id".into(), "token".into()];

    let mut missing = seen(
        "orders/orders.toml / A missing order",
        "/orders/999",
        "GET",
        "http://api.test/orders/999",
        404,
        r#"{"error":"not found","code":404}"#,
    );
    missing.request_headers = bearer();

    // A token written into a path, a password in the URL.
    let bot = seen(
        "bot.toml / Who am I",
        "https://ada:urlpassw0rd@hooks.test/bot123456:AAH8kqLongSecretTokenValue99/getMe",
        "GET",
        "https://ada:urlpassw0rd@hooks.test/bot123456:AAH8kqLongSecretTokenValue99/getMe",
        200,
        r#"{"ok":true}"#,
    );

    // OAuth 2, with an API key in the query as well.
    let mut daily = seen(
        "reports.toml / Daily report",
        "{{reports}}/daily",
        "GET",
        "https://reports.test:8443/v2/daily?api_key=k3y-s3cr3t-v4lue&day=2027-01-01",
        200,
        r#"{"items":[{"tea":"Assam","sold":12}],"total":1}"#,
    );
    daily.request_headers = vec![("authorization".into(), "Bearer oauthTOKEN123".into())];
    daily.flow.auth = Some("OAuth 2".into());
    daily.flow.token = Some(TokenFetch {
        url: "https://login.test/oauth/token".into(),
        grant: "client_credentials".into(),
    });

    run_of(vec![
        file("/home/ada/work/shop/auth.toml", vec![login]),
        file(
            "/home/ada/work/shop",
            vec![place, get.clone(), get.clone(), get, missing],
        ),
        file("/home/ada/work/shop/bot.toml", vec![bot]),
        file(
            "/home/ada/work/shop/reports.toml",
            vec![daily.clone(), daily],
        ),
    ])
}

fn fixtures() -> Vec<Fixture> {
    let one = Fixture::parse(
        r#"method = "POST"
path = "/hooks/payments?key=abc123def"
body = '{"id":"evt_001","type":"payment.succeeded","data":{"id":"pay_123","amount":2500,"currency":"inr"}}'

[headers]
content-type = "application/json"
user-agent = "ExamplePay-Webhooks/1.0"
x-examplepay-signature = "t=1767225600,v1=made-up-signature"
"#,
    )
    .unwrap();
    vec![one.clone(), one]
}

fn shop_diagrams() -> Diagrams {
    build("Tea shop", Some(&shop()), &fixtures())
}

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/uml/golden")
}

#[test]
fn every_format_matches_its_golden_file() {
    let files = shop_diagrams().files(&Format::ALL);
    let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "sequence.mmd",
            "classes.mmd",
            "components.mmd",
            "sequence.puml",
            "classes.puml",
            "components.puml",
            "api.drawio",
            "sequence.svg",
            "classes.svg",
            "components.svg",
        ]
    );
    let dir = golden_dir();
    if std::env::var_os("UML_BLESS").is_some() {
        std::fs::create_dir_all(&dir).unwrap();
        for (name, text) in &files {
            std::fs::write(dir.join(name), text).unwrap();
        }
    }
    for (name, text) in &files {
        let kept = std::fs::read_to_string(dir.join(name))
            .unwrap_or_else(|e| panic!("{name}: {e} (write it with UML_BLESS=1 cargo test uml)"));
        assert!(
            kept == *text,
            "{name} is not what tests/uml/golden has. If the change is meant, run \
             `UML_BLESS=1 cargo test uml` and read the diff.\n--- got ---\n{text}"
        );
    }
}

#[test]
fn the_same_run_gives_the_same_bytes() {
    let first = shop_diagrams().files(&Format::ALL);
    let again = build("Tea shop", Some(&shop().clone()), &fixtures()).files(&Format::ALL);
    assert_eq!(first, again);
    // Nothing that changes from run to run: how long a test took, when
    // the run started.
    let mut later = shop();
    later.started = 1_800_000_000_000;
    later.ms = 99_999;
    for result in later.files.iter_mut().flat_map(|f| &mut f.results) {
        result.outcome = Outcome::Passed { ms: 777 };
    }
    assert_eq!(
        first,
        build("Tea shop", Some(&later), &fixtures()).files(&Format::ALL)
    );
}

#[test]
fn no_secret_reaches_any_file() {
    let d = shop_diagrams();
    for (name, text) in d.files(&Format::ALL) {
        for secret in SECRETS {
            assert!(!text.contains(secret), "{name} has the secret {secret}");
        }
        // Nor where the files are on the computer that ran the tests.
        assert!(!text.contains("/home/ada"), "{name} has a home folder");
    }
    // What stands in their place: the token in the path is hidden, the
    // fetched token is never shown, and auth is named, not quoted.
    let text = mermaid::sequence(&d);
    assert!(text.contains(&format!("GET /{HIDDEN}/getMe")), "{text}");
    assert!(text.contains(&format!("access token {HIDDEN}")));
    assert!(text.contains("POST /orders (Bearer)"));
    assert!(text.contains("GET /v2/daily (OAuth 2)") || text.contains("GET /daily (OAuth 2)"));
    assert!(text.contains("p2 as hooks.test") || text.contains("as hooks.test"));
    // Variables go by name.
    assert!(text.contains("saves token"));
    assert!(text.contains("uses order_id (saved by Place an order)"));
}

#[test]
fn secrets_are_found_where_they_hide() {
    let mut s = seen("a", "/a", "GET", "http://h/a?token=querytoken1", 200, "");
    s.request_headers = vec![
        // "ada:opensesame" in base64.
        ("Authorization".into(), "Basic YWRhOm9wZW5zZXNhbWU=".into()),
        ("X-API-Key".into(), "keykeykey".into()),
        ("Cookie".into(), "session=cookievalue; theme=dark".into()),
    ];
    s.request_body = Some("grant_type=password&password=formpass1&username=ada".into());
    s.response_body = r#"{"user":{"api_key":"nested-key-1"},"pin":123456,"name":"Ada"}"#.into();
    let secrets = Secrets::of(&[s], &[]);
    let text = "YWRhOm9wZW5zZXNhbWU= opensesame keykeykey cookievalue querytoken1 formpass1 \
                nested-key-1 Ada";
    assert_eq!(
        secrets.scrub(text),
        format!("{HIDDEN} {HIDDEN} {HIDDEN} {HIDDEN} {HIDDEN} {HIDDEN} {HIDDEN} Ada")
    );
    // Very short values are left: hiding every "1" or "on" helps nobody.
    let mut short = seen("a", "/a", "GET", "http://h/a?token=on", 200, "");
    short.request_headers = vec![("X-API-Key".into(), "1".into())];
    assert_eq!(Secrets::of(&[short], &[]).scrub("on 1 plain"), "on 1 plain");
    assert!(looks_secret("bot123456:AAH8kqLongSecretTokenValue99"));
    assert!(looks_secret("0123456789abcdef0123456789abcdef"));
    assert!(!looks_secret("orders"));
    assert!(!looks_secret("a-rather-long-but-plain-name"));
}

#[test]
fn the_sequence_tells_the_run_in_order() {
    let d = shop_diagrams();
    let names: Vec<&str> = d
        .sequence
        .participants
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "You",
            "Hermetic",
            "api.test",
            "Webhook catcher",
            "hooks.test",
            "login.test",
            "reports.test:8443",
            "ExamplePay-Webhooks",
        ]
    );
    let titles: Vec<&str> = d.sequence.groups.iter().map(|g| g.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "",
            "auth",
            "orders",
            "bot",
            "reports",
            "",
            "Recorded webhooks"
        ]
    );
    let text = mermaid::sequence(&d);
    // The webhook comes from the service to the catcher, after the answer.
    let at = |needle: &str| {
        text.find(needle)
            .unwrap_or_else(|| panic!("no {needle:?} in\n{text}"))
    };
    assert!(at("p2-->>p1: 201 Created") < at("p2->>p3: POST /hooks/orders"));
    assert!(at("p2->>p3: POST /hooks/orders") < at("p3-->>p2: 200 OK"));
    // Three of the same in a row are drawn once and counted.
    // (The fourth, to an order that isn't there, got another answer.)
    assert_eq!(text.matches("GET /orders/{order_id} (Bearer)").count(), 2);
    assert!(text.contains("GET /orders/{order_id} (Bearer) (×3)"));
    assert!(text.contains("p2-->>p1: 404 Not Found"));
    // The token is fetched once, before the first request that needs it.
    assert_eq!(
        text.matches("POST /oauth/token (client_credentials)")
            .count(),
        1
    );
    assert!(at("POST /oauth/token") < at("GET /daily (OAuth 2) (×2)"));
    // Two recorded webhooks that are the same are one arrow.
    assert!(text.contains("p7->>p3: POST /hooks/payments (×2)"));
    assert!(text.trim_end().ends_with("end"));
    assert!(text.contains("p1-->>p0: 9 passed"));
}

#[test]
fn a_long_run_is_cut_with_a_note() {
    let results: Vec<Seen> = (0..MAX_REQUESTS + 12)
        .map(|i| {
            seen(
                &format!("t{i}"),
                &format!("/things/kind{i}"),
                "GET",
                &format!("http://h/things/kind{i}"),
                200,
                "{}",
            )
        })
        .collect();
    let d = build("Long", Some(&run_of(vec![file("long.toml", results)])), &[]);
    let text = plantuml::sequence(&d);
    assert_eq!(text.matches("p1 -> p2: GET").count(), MAX_REQUESTS);
    assert!(text.contains("note over p1: … 12 more requests"), "{text}");
    // The overview still has them all.
    assert_eq!(
        d.components.services[0].groups[0].endpoints.len(),
        MAX_REQUESTS + 12
    );
}

#[test]
fn iterations_that_repeat_are_counted() {
    let one = || seen("t", "/a", "GET", "http://h/a", 200, "{}");
    let run = run_of(vec![
        file("a.toml (iteration 1)", vec![one()]),
        file("a.toml (iteration 2)", vec![one()]),
        file("a.toml (iteration 3)", vec![one()]),
    ]);
    let d = build("It", Some(&run), &[]);
    let titles: Vec<&str> = d.sequence.groups.iter().map(|g| g.title.as_str()).collect();
    assert_eq!(titles, ["", "a.toml (×3)", ""]);
    // One that differs is drawn, under its own name.
    let run = run_of(vec![
        file("a.toml (iteration 1)", vec![one()]),
        file(
            "a.toml (iteration 2)",
            vec![seen("t", "/b", "GET", "http://h/b", 200, "{}")],
        ),
    ]);
    let d = build("It", Some(&run), &[]);
    let titles: Vec<&str> = d.sequence.groups.iter().map(|g| g.title.as_str()).collect();
    assert_eq!(titles, ["", "a.toml", "a.toml (iteration 2)", ""]);
}

#[test]
fn classes_come_from_the_json_seen() {
    let d = shop_diagrams();
    let class = |name: &str| {
        d.classes
            .classes
            .iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("no class {name} in {:#?}", d.classes.classes))
    };
    let fields =
        |name: &str| -> Vec<String> { class(name).fields.iter().map(Field::text).collect() };
    let names: Vec<&str> = d.classes.classes.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "LoginRequest",
            "Login",
            "OrderRequest",
            "Customer",
            "Order",
            "Item",
            "Error",
            "GetMe",
            "DailyList",
            "DailyListItem",
            "OrderWebhook",
            "OrderWebhookOrder",
            "PaymentWebhook",
            "Data",
        ]
    );
    // Names and types only: `password: string`, never the password.
    assert_eq!(
        fields("LoginRequest"),
        ["username: string", "password: string"]
    );
    assert_eq!(class("LoginRequest").kind, "request");
    // The order made and the order fetched are one class: a field only
    // one of them had is optional, one that was null says so, and a
    // string that is always a date-time is called that.
    assert_eq!(
        fields("Order"),
        [
            "id: integer",
            "status: string",
            "customer: Customer",
            "items: Item[]",
            "created?: date-time",
            "note?: null",
        ]
    );
    // The customer in the request and in the response is the same class.
    assert_eq!(fields("Customer"), ["name: string", "email: email"]);
    assert_eq!(class("Customer").kind, "");
    assert_eq!(class("Error").kind, "error");
    assert_eq!(fields("Error"), ["error: string", "code: integer"]);
    // `{ "items": [...], "total": 1 }` is a list, and its items are not
    // the order's items, so they get a name of their own.
    assert_eq!(
        fields("DailyList"),
        ["items: DailyListItem[]", "total: integer"]
    );
    // Which class holds which.
    let links: Vec<String> = d
        .classes
        .links
        .iter()
        .map(|l| {
            format!(
                "{} -{}-> {}{}",
                d.classes.classes[l.from].name,
                l.label,
                d.classes.classes[l.to].name,
                if l.many { " *" } else { "" }
            )
        })
        .collect();
    assert_eq!(
        links,
        [
            "OrderRequest -customer-> Customer",
            "Order -customer-> Customer",
            "Order -items-> Item *",
            "DailyList -items-> DailyListItem *",
            "OrderWebhook -order-> OrderWebhookOrder",
            "PaymentWebhook -data-> Data",
        ]
    );
}

#[test]
fn names_are_made_the_same_way_every_time() {
    let none = &Secrets::default();
    // A key in a path never becomes a name (or a group's name).
    assert_eq!(
        resource_name("/hooks/0123456789abcdef0123456789abcdef", none),
        "Hook"
    );
    let mut s = seen(
        "call",
        "http://h/Zx81kQ7pLm2Nv5Rt9Wy3/send",
        "POST",
        "http://h/Zx81kQ7pLm2Nv5Rt9Wy3/send",
        200,
        r#"{"ok":true}"#,
    );
    s.request_headers = vec![("X-Token".into(), "sekret-value".into())];
    let mut t = s.clone();
    t.template = "http://h/items/sekret-value".into();
    t.url = t.template.clone();
    let d = build("K", Some(&run_of(vec![file("k.toml", vec![s, t])])), &[]);
    for (name, text) in d.files(&Format::ALL) {
        assert!(!text.contains("Zx81kQ7pLm2Nv5Rt9Wy3"), "{name}: {text}");
        assert!(!text.to_lowercase().contains("sekret"), "{name}: {text}");
    }
    assert_eq!(d.components.services[0].groups[0].name, HIDDEN);
    let names: Vec<&str> = d.classes.classes.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Send", "Item"]);
    assert_eq!(resource_name("/shop/orders/{order_id}", none), "Order");
    assert_eq!(resource_name("/categories", none), "Category");
    assert_eq!(resource_name("/addresses/{id}/boxes", none), "Box");
    assert_eq!(resource_name("/status", none), "Status");
    assert_eq!(resource_name("/users.json", none), "User");
    assert_eq!(resource_name("/", none), "Object");
    assert_eq!(resource_name("/2fa-codes", none), "N2faCode");
    assert_eq!(webhook_class("hooks.payments", none), "PaymentWebhook");
    assert_eq!(webhook_class("webhook", none), "Webhook");
    assert_eq!(pascal("tea_id"), "TeaId");
    assert_eq!(singular("data"), "data");
    assert_eq!(singular("glasses"), "glass");
}

#[test]
fn the_overview_groups_endpoints_and_says_which_need_auth() {
    let d = shop_diagrams();
    let c = &d.components;
    let shown: Vec<String> = c
        .services
        .iter()
        .map(|s| {
            let groups: Vec<String> = s
                .groups
                .iter()
                .map(|g| {
                    let list: Vec<String> = g.endpoints.iter().map(Endpoint::text).collect();
                    format!("{}: {}", g.name, list.join(", "))
                })
                .collect();
            format!("{} [{}]", s.name, groups.join("; "))
        })
        .collect();
    assert_eq!(
        shown,
        [
            "api.test [auth: POST /login; orders: POST /orders (Bearer), GET /orders/{order_id} (Bearer)]",
            format!("hooks.test [bot: GET /{HIDDEN}/getMe]").as_str(),
            "login.test [OAuth 2: POST /oauth/token]",
            "reports.test:8443 [reports: GET /daily (OAuth 2)]",
            "ExamplePay-Webhooks []",
        ]
    );
    let hooks: Vec<String> = c
        .hooks
        .iter()
        .map(|h| format!("{} {}", c.services[h.service].name, h.text))
        .collect();
    assert_eq!(
        hooks,
        [
            "api.test POST /hooks/orders",
            "ExamplePay-Webhooks POST /hooks/payments"
        ]
    );
}

#[test]
fn a_test_that_posts_to_the_catcher_names_no_port() {
    // As in samples/webhook.toml: the request goes straight to the
    // catcher, whose port is new on every run.
    let mut s = seen(
        "payment webhook arrives",
        "{{catcher}}/hooks/payments",
        "POST",
        "http://127.0.0.1:49731/hooks/payments",
        200,
        "",
    );
    s.webhook = Some(SeenWebhook {
        method: "POST".into(),
        path: "/hooks/payments".into(),
        headers: vec![],
        body: r#"{"type":"payment.succeeded"}"#.into(),
    });
    let d = build(
        "Hooks",
        Some(&run_of(vec![file("webhook.toml", vec![s])])),
        &[],
    );
    for (name, text) in d.files(&Format::ALL) {
        assert!(!text.contains("49731"), "{name} has the catcher's port");
    }
    let text = plantuml::sequence(&d);
    assert!(text.contains("p1 -> p2: POST /hooks/payments"), "{text}");
    assert!(text.contains("note over p2: webhook caught"));
}

#[test]
fn grpc_and_websocket_calls_are_drawn() {
    let grpc = seen(
        "Say hello",
        "grpc://127.0.0.1:50051",
        "POST",
        "grpc://127.0.0.1:50051/helloworld.Greeter/SayHello",
        200,
        r#"{"message":"Hello Ada"}"#,
    );
    let ws = seen(
        "Chat",
        "ws://127.0.0.1:8080/chat",
        "GET",
        "ws://127.0.0.1:8080/chat",
        101,
        r#"["hello"]"#,
    );
    let d = build(
        "Both",
        Some(&run_of(vec![file("both.toml", vec![grpc, ws])])),
        &[],
    );
    let text = plantuml::sequence(&d);
    assert!(
        text.contains("p1 -> p2: gRPC /helloworld.Greeter/SayHello"),
        "{text}"
    );
    assert!(text.contains("participant \"127.0.0.1:50051\" as p2"));
    assert!(text.contains("p1 -> p3: WebSocket /chat"), "{text}");
    assert!(text.contains("p3 --> p1: 101 Switching Protocols"));
    // A gRPC message is described by its .proto file, not drawn here.
    assert!(d.classes.classes.is_empty(), "{:?}", d.classes.classes);
    assert_eq!(d.components.services.len(), 2);
}

#[test]
fn nothing_seen_draws_nothing() {
    let d = build("Empty", None, &[]);
    assert!(d.is_empty());
    assert!(d.files(&Format::ALL).is_empty());
    assert!(d.sequence_svg().is_none());
    // No JSON: the other two diagrams are still drawn.
    let run = run_of(vec![file(
        "a.toml",
        vec![seen("t", "/a", "GET", "http://h/a", 204, "")],
    )]);
    let d = build("Plain", Some(&run), &[]);
    let names: Vec<String> = d
        .files(&[Format::Mermaid])
        .into_iter()
        .map(|f| f.0)
        .collect();
    assert_eq!(names, ["sequence.mmd", "components.mmd"]);
    // Only the formats asked for.
    let names: Vec<String> = d.files(&[Format::Svg]).into_iter().map(|f| f.0).collect();
    assert_eq!(names, ["sequence.svg", "components.svg"]);
    assert_eq!(Format::parse("PlantUML"), Some(Format::Plantuml));
    assert_eq!(Format::parse("png"), None);
}

#[test]
fn awkward_text_is_kept_inside_its_label() {
    let mut s = seen(
        "odd; \"name\" <b>",
        "/a;b/<x>/say \"hi\"#frag",
        "GET",
        "http://h/a;b/%3Cx%3E/q",
        200,
        r#"{"a b":1,"c(d)":"x","e{f}":true,"g<h>":null,"i&j":2}"#,
    );
    s.flow.saves = vec!["x;y".into()];
    let d = build(
        "A & B <i>\"q\"</i>",
        Some(&run_of(vec![file("odd <f>.toml", vec![s])])),
        &[],
    );
    // Mermaid: no bare `;`, `#`, `<` or `"` in a label.
    let text = mermaid::sequence(&d);
    for line in text.lines().filter(|l| l.contains(": ")) {
        let label = line.split_once(": ").unwrap().1;
        let plain = label
            .replace("#35;", "")
            .replace("#59;", "")
            .replace("#lt;", "")
            .replace("#gt;", "")
            .replace("#quot;", "");
        assert!(!plain.contains([';', '#', '<', '>', '"']), "{line}");
    }
    check_mermaid(&d);
    check_plantuml(&d);
    // XML stays well formed whatever the text.
    for (name, text) in d.files(&[Format::Drawio, Format::Svg]) {
        xml(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

// ------------------------------------------------------- the shape of Mermaid

/// Checks the structure of the three Mermaid texts: the right first
/// line, blocks that are closed, and nothing used that wasn't declared.
fn check_mermaid(d: &Diagrams) {
    // sequenceDiagram
    let text = mermaid::sequence(d);
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("sequenceDiagram"));
    let mut declared = HashSet::new();
    let mut open = 0;
    for line in lines {
        let line = line.trim();
        let mut words = line.split_whitespace();
        match words.next().unwrap() {
            "actor" | "participant" => {
                let id = words.next().unwrap();
                assert_eq!(words.next(), Some("as"), "{line}");
                assert!(declared.insert(id.to_string()), "{id} declared twice");
            }
            "rect" => open += 1,
            "end" => {
                assert!(open > 0, "end with no rect");
                open -= 1;
            }
            "Note" => {
                assert_eq!(words.next(), Some("over"), "{line}");
                let (who, text) = line["Note over ".len()..].split_once(": ").expect(line);
                for id in who.split(',') {
                    assert!(declared.contains(id), "{line}: {id} not declared");
                }
                assert!(!text.is_empty());
            }
            _ => {
                // A message: `p1->>p2: text` or `p2-->>p1: text`.
                let (arrow, text) = line.split_once(": ").expect(line);
                let (from, to) = arrow
                    .split_once("-->>")
                    .or_else(|| arrow.split_once("->>"))
                    .expect(line);
                assert!(declared.contains(from), "{line}: {from} not declared");
                assert!(declared.contains(to), "{line}: {to} not declared");
                assert!(!text.is_empty(), "{line}");
            }
        }
    }
    assert_eq!(open, 0, "a rect is not closed");

    // classDiagram
    let text = mermaid::classes(d);
    if !d.classes.classes.is_empty() {
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("classDiagram"));
        let mut classes = HashSet::new();
        let mut inside = false;
        for line in lines {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("class ") {
                assert!(!inside, "{line}");
                let name = rest.strip_suffix(" {").expect(line);
                assert!(
                    name.chars().all(|c| c.is_ascii_alphanumeric())
                        && name.starts_with(|c: char| c.is_ascii_alphabetic()),
                    "{name} is no class name"
                );
                assert!(classes.insert(name.to_string()), "{name} twice");
                inside = true;
            } else if line == "}" {
                assert!(inside);
                inside = false;
            } else if inside {
                // A member, or the `<<kind>>` line: nothing that would
                // end the class or make a method of it.
                assert!(!line.contains(['{', '}', '(', ')', '~']), "{line}");
                assert!(!line.ends_with(['*', '$']), "{line}");
            } else {
                // `A --> "1" B : label`
                let (ends, label) = line.split_once(" : ").expect(line);
                let words: Vec<&str> = ends.split_whitespace().collect();
                assert_eq!(words.len(), 4, "{line}");
                assert!(classes.contains(words[0]), "{line}");
                assert_eq!(words[1], "-->");
                assert!(words[2] == "\"1\"" || words[2] == "\"*\"", "{line}");
                assert!(classes.contains(words[3]), "{line}");
                assert!(!label.is_empty());
            }
        }
        assert!(!inside, "a class is not closed");
    }

    // flowchart
    let text = mermaid::components(d);
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("flowchart LR"));
    let mut nodes = HashSet::new();
    let mut open = 0;
    for line in lines {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("subgraph ") {
            let (id, label) = rest.split_once('[').expect(line);
            assert!(label.starts_with('"') && label.ends_with("\"]"), "{line}");
            assert!(nodes.insert(id.to_string()), "{id} twice");
            open += 1;
        } else if line == "end" {
            assert!(open > 0);
            open -= 1;
        } else if let Some((from, rest)) = line.split_once(" --> ") {
            assert!(nodes.contains(from) && nodes.contains(rest), "{line}");
        } else if let Some((from, rest)) = line.split_once(" -. \"") {
            let (_, to) = rest.split_once("\" .-> ").expect(line);
            assert!(nodes.contains(from) && nodes.contains(to), "{line}");
        } else {
            let (id, label) = line.split_once('[').expect(line);
            assert!(label.starts_with('"') && label.ends_with("\"]"), "{line}");
            // The label itself has no quote in it.
            assert!(!label[1..label.len() - 2].contains('"'), "{line}");
            assert!(nodes.insert(id.to_string()), "{id} twice");
        }
    }
    assert_eq!(open, 0, "a subgraph is not closed");
}

fn check_plantuml(d: &Diagrams) {
    for text in [
        plantuml::sequence(d),
        plantuml::classes(d),
        plantuml::components(d),
    ] {
        assert!(text.starts_with("@startuml\n"), "{text}");
        assert!(text.ends_with("@enduml\n"), "{text}");
        assert_eq!(text.matches("@startuml").count(), 1);
        // Every quoted name is closed on its own line.
        for line in text.lines() {
            assert_eq!(line.matches('"').count() % 2, 0, "{line}");
        }
        // Blocks are closed.
        let opened = text
            .lines()
            .filter(|l| l.starts_with("group ") || l.trim_end().ends_with('{'))
            .count();
        let closed = text
            .lines()
            .filter(|l| *l == "end" || l.trim() == "}")
            .count();
        assert_eq!(opened, closed, "{text}");
    }
    let text = plantuml::sequence(d);
    for line in text
        .lines()
        .filter(|l| l.contains(" -> ") || l.contains(" --> "))
    {
        let arrow = line.split_once(": ").expect(line).0;
        for id in arrow.split([' ', '-', '>']).filter(|w| !w.is_empty()) {
            assert!(
                text.contains(&format!("\" as {id}\n")),
                "{line}: {id} not declared"
            );
        }
    }
}

#[test]
fn mermaid_and_plantuml_are_well_formed() {
    let d = shop_diagrams();
    check_mermaid(&d);
    check_plantuml(&d);
    // The three Mermaid kinds, and the class diagram's parts.
    assert!(
        mermaid::classes(&d)
            .contains("    class Order {\n        <<response>>\n        id: integer\n")
    );
    assert!(mermaid::classes(&d).contains("    Order --> \"*\" Item : items\n"));
    assert!(plantuml::classes(&d).contains("class Order <<response>> {\n  id: integer\n"));
    assert!(plantuml::components(&d).contains("s0 ..> catcher : POST /hooks/orders\n"));
    assert!(mermaid::components(&d).contains("    s0 -. \"POST /hooks/orders\" .-> catcher\n"));
}

// --------------------------------------------------------------- XML checks

/// One element: its name, its attributes, and its parent's place in the
/// list (None for the root).
struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    parent: Option<usize>,
}

impl Element {
    fn get(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Reads XML of the plain kind written here (elements, attributes in
/// double quotes, text; no comments or CDATA) and says what is wrong if
/// it is not well formed: a tag not closed, an attribute given twice, a
/// bare `&` or `<`.
fn xml(text: &str) -> Result<Vec<Element>, String> {
    fn entities(text: &str) -> Result<(), String> {
        let mut rest = text;
        while let Some(at) = rest.find('&') {
            let tail = &rest[at..];
            let end = tail.find(';').ok_or("a bare &")?;
            let name = &tail[1..end];
            let known = matches!(name, "amp" | "lt" | "gt" | "quot" | "apos")
                || name.strip_prefix('#').is_some_and(|n| {
                    !n.is_empty() && n.chars().all(|c| c.is_ascii_hexdigit() || c == 'x')
                });
            if !known {
                return Err(format!("unknown entity &{name};"));
            }
            rest = &tail[end + 1..];
        }
        Ok(())
    }
    let mut elements: Vec<Element> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut roots = 0;
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        let between = &rest[..at];
        if between.contains('>') {
            return Err(format!("a bare > in {between:?}"));
        }
        entities(between)?;
        if open.is_empty() && !between.trim().is_empty() {
            return Err(format!("text outside the root: {between:?}"));
        }
        let tail = &rest[at + 1..];
        let end = tail.find('>').ok_or("a tag is not closed")?;
        let tag = &tail[..end];
        rest = &tail[end + 1..];
        if let Some(name) = tag.strip_prefix('/') {
            let last = open.pop().ok_or(format!("</{name}> closes nothing"))?;
            if elements[last].name != name {
                return Err(format!("</{name}> closes <{}>", elements[last].name));
            }
            continue;
        }
        let (tag, empty) = match tag.strip_suffix('/') {
            Some(tag) => (tag, true),
            None => (tag, false),
        };
        let (name, mut attrs) = tag.split_once(' ').unwrap_or((tag, ""));
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(format!("a strange tag <{tag}>"));
        }
        let mut attributes: Vec<(String, String)> = Vec::new();
        loop {
            attrs = attrs.trim_start();
            if attrs.is_empty() {
                break;
            }
            let (key, after) = attrs.split_once("=\"").ok_or(format!("in <{tag}>"))?;
            let (value, after) = after.split_once('"').ok_or(format!("in <{tag}>"))?;
            if value.contains('<') {
                return Err(format!("a bare < in {key}=\"{value}\""));
            }
            entities(value)?;
            if attributes.iter().any(|(k, _)| k == key) {
                return Err(format!("{key} twice in <{name}>"));
            }
            attributes.push((key.to_string(), value.to_string()));
            attrs = after;
        }
        if open.is_empty() {
            roots += 1;
        }
        elements.push(Element {
            name: name.to_string(),
            attributes,
            parent: open.last().copied(),
        });
        if !empty {
            open.push(elements.len() - 1);
        }
    }
    if !rest.trim().is_empty() {
        return Err("text after the root".into());
    }
    if !open.is_empty() {
        return Err(format!("<{}> is not closed", elements[open[0]].name));
    }
    if roots != 1 {
        return Err(format!("{roots} roots"));
    }
    Ok(elements)
}

#[test]
fn the_xml_check_catches_mistakes() {
    assert!(xml("<a><b x=\"1\"/>t</a>\n").is_ok());
    assert!(xml("<a><b></a>").is_err());
    assert!(xml("<a x=\"1\" x=\"2\"/>").is_err());
    assert!(xml("<a>fish & chips</a>").is_err());
    assert!(xml("<a x=\"<\"/>").is_err());
    assert!(xml("<a/><b/>").is_err());
    assert!(xml("<a>").is_err());
}

#[test]
fn the_drawio_file_is_well_formed() {
    let d = shop_diagrams();
    let files = d.files(&[Format::Drawio]);
    let (name, text) = &files[0];
    assert_eq!(name, "api.drawio");
    let elements = xml(text).unwrap();
    assert_eq!(elements[0].name, "mxfile");
    // Plain XML, not the compressed kind: a page's cells can be read.
    let pages: Vec<usize> = (0..elements.len())
        .filter(|&i| elements[i].name == "diagram")
        .collect();
    let names: Vec<&str> = pages
        .iter()
        .map(|&i| elements[i].get("name").unwrap())
        .collect();
    assert_eq!(names, ["Sequence", "Data model", "Overview"]);
    // Which element is inside which, by walking up the parents.
    let inside = |mut i: usize, page: usize| {
        while let Some(p) = elements[i].parent {
            if p == page {
                return true;
            }
            i = p;
        }
        false
    };
    let mut all_ids = HashSet::new();
    for &page in &pages {
        assert_eq!(elements[page].parent, Some(0));
        let model = page + 1;
        assert_eq!(elements[model].name, "mxGraphModel");
        assert_eq!(elements[model + 1].name, "root");
        let cells: Vec<usize> = (0..elements.len())
            .filter(|&i| elements[i].name == "mxCell" && inside(i, page))
            .collect();
        // The two cells every page starts with.
        assert_eq!(elements[cells[0]].get("id"), Some("0"));
        assert_eq!(elements[cells[0]].get("parent"), None);
        assert_eq!(elements[cells[1]].get("id"), Some("1"));
        assert_eq!(elements[cells[1]].get("parent"), Some("0"));
        let ids: Vec<&str> = cells
            .iter()
            .map(|&i| elements[i].get("id").unwrap())
            .collect();
        let unique: HashSet<&str> = ids.iter().copied().collect();
        assert_eq!(unique.len(), ids.len(), "an id is used twice on a page");
        assert!(cells.len() > 4, "a page with nothing on it");
        for &cell in &cells[2..] {
            let e = &elements[cell];
            let id = e.get("id").unwrap();
            // Unique in the whole file too.
            assert!(all_ids.insert(id.to_string()), "{id} is on two pages");
            // A box or a line, never both, with a style and a geometry.
            let vertex = e.get("vertex") == Some("1");
            let edge = e.get("edge") == Some("1");
            assert!(vertex != edge, "{id}");
            assert!(e.get("style").is_some_and(|s| s.ends_with(';')), "{id}");
            let geometry = &elements[cell + 1];
            assert_eq!(geometry.name, "mxGeometry", "{id}");
            assert_eq!(geometry.parent, Some(cell));
            assert_eq!(geometry.get("as"), Some("geometry"));
            // Its parent, and the shapes a line joins, are on this page.
            for key in ["parent", "source", "target"] {
                if let Some(other) = e.get(key) {
                    assert!(unique.contains(other), "{id}: {key} {other} is not there");
                }
            }
            if vertex {
                for key in ["width", "height"] {
                    let size: i32 = geometry.get(key).unwrap().parse().unwrap();
                    assert!(size > 0, "{id}: {key} {size}");
                }
            } else if e.get("source").is_none() {
                // A free line says where it starts and ends.
                assert_eq!(elements[cell + 2].get("as"), Some("sourcePoint"));
                assert_eq!(elements[cell + 3].get("as"), Some("targetPoint"));
            }
            // Only the plain shapes: no `shape=` from a shape library.
            let style = e.get("style").unwrap();
            assert!(
                !style.contains("shape=") && !style.contains("stencil"),
                "{style}"
            );
        }
    }
    // Labels are HTML inside XML: escaped twice.
    let d = build(
        "A&B",
        Some(&run_of(vec![file(
            "a.toml",
            vec![seen("t", "/a", "GET", "http://h/a", 200, "")],
        )])),
        &[],
    );
    let text = &d.files(&[Format::Drawio])[0].1;
    assert!(text.contains("value=\"run A&amp;amp;B\""), "{text}");
}

#[test]
fn the_pictures_are_well_formed_and_fit() {
    let d = shop_diagrams();
    let scenes = d.scenes();
    assert_eq!(scenes.len(), 3);
    for (name, scene) in &scenes {
        let text = svg::render(scene);
        let elements = xml(&text).unwrap_or_else(|e| panic!("{name}.svg: {e}"));
        assert_eq!(elements[0].name, "svg");
        assert_eq!(elements[0].get("xmlns"), Some("http://www.w3.org/2000/svg"));
        assert_eq!(
            elements[0].get("viewBox").unwrap(),
            format!("0 0 {} {}", scene.width, scene.height)
        );
        // Everything is on the sheet.
        for s in &scene.shapes {
            assert!(
                s.x >= 0 && s.y >= 0,
                "{name}: {:?} is off the sheet",
                s.title
            );
            assert!(
                s.x + s.w <= scene.width && s.y + s.h <= scene.height,
                "{name}: {:?} is off the sheet",
                s.title
            );
        }
        for l in &scene.lines {
            for (x, y) in [(l.x1, l.y1), (l.x2, l.y2)] {
                assert!(
                    (0..=scene.width).contains(&x) && (0..=scene.height).contains(&y),
                    "{name}: a line is off the sheet"
                );
            }
        }
        // No box lies on another, unless it is inside it.
        let boxes: Vec<&layout::Shape> = scene
            .shapes
            .iter()
            .filter(|s| s.look != layout::Look::Frame)
            .collect();
        for (i, a) in boxes.iter().enumerate() {
            for b in &boxes[i + 1..] {
                let apart =
                    a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(apart, "{name}: {:?} and {:?} overlap", a.title, b.title);
            }
        }
    }
    // The sequence picture has its arrows and its words.
    let text = d.sequence_svg().unwrap();
    assert!(text.contains(">POST /orders (Bearer)</text>"));
    assert!(text.contains("marker-end=\"url(#hm-filled)\""));
    assert!(text.contains("stroke-dasharray"));
}

#[test]
fn recorded_webhooks_are_told_from_tests() {
    let dir = std::env::temp_dir().join(format!("hermetic-uml-split-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("fixtures")).unwrap();
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    let hook = "method = \"POST\"\npath = \"/hooks/a\"\nbody = '{\"n\":1}'\n";
    std::fs::write(dir.join("fixtures/002-b.toml"), hook.replace("/a", "/b")).unwrap();
    std::fs::write(dir.join("fixtures/001-a.toml"), hook).unwrap();
    let test = "[[test]]\nname = \"t\"\nurl = \"http://127.0.0.1:1/\"\n";
    std::fs::write(dir.join("tests/t.toml"), test).unwrap();
    std::fs::write(dir.join("one.toml"), test).unwrap();
    let (tests, fixtures) = split_fixtures(&[
        dir.join("tests"),
        dir.join("fixtures"),
        dir.join("one.toml"),
        dir.join("fixtures/001-a.toml"),
    ])
    .unwrap();
    assert_eq!(tests, [dir.join("tests"), dir.join("one.toml")]);
    // A folder's fixtures come in the order of their names.
    let paths: Vec<&str> = fixtures.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["/hooks/a", "/hooks/b", "/hooks/a"]);
    // Drawn with no run at all.
    let d = build("Hooks", None, &fixtures);
    let text = mermaid::sequence(&d);
    assert!(text.contains("participant p0 as Webhook catcher"), "{text}");
    assert!(text.contains("p1->>p0: POST /hooks/a"));
    assert!(!d.components.hermetic);
    assert_eq!(d.classes.classes[0].name, "AWebhook");
    let _ = std::fs::remove_dir_all(&dir);
}
