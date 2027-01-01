//! The promise of docs/stability.md, checked: files written for an
//! earlier 1.x version still load, and mean what they meant.
//!
//! The files under tests/compat/ are frozen copies of each format as it
//! was in that version. If a change makes one of these tests fail, the
//! change breaks people's files: change the code, not the files.

use std::path::{Path, PathBuf};

use hermetic::cassette::Cassette;
use hermetic::fixture::Fixture;
use hermetic::runner::prepare;
use hermetic::suite::Suite;
use hermetic::testfile::TestFile;
use hermetic::toml_collection;
use hermetic::vars::Vars;
use serde_json::{Value, json};

fn v1(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/compat/v1")
        .join(name)
}

#[test]
fn v1_test_file() {
    let file = TestFile::load(&v1("everything.toml")).unwrap();
    let names: Vec<&str> = file.tests.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Create user",
            "Raw body, lower-case method",
            "GraphQL",
            "WebSocket",
            "Scripts",
            "Signed request and a webhook",
            "Replay a fixture",
        ]
    );
    assert_eq!(file.vars["count"], json!(3));
    assert_eq!(file.vars["flag"], json!(true));
    assert_eq!(
        file.env["staging"]["base_url"],
        json!("https://staging.example.com")
    );

    // What each test sends, with its variables filled in.
    let mut vars: Vars = file.vars.clone();
    vars.insert("user_id".into(), json!(7));
    vars.insert("first_tag".into(), json!("a"));
    vars.insert("catcher".into(), json!("http://127.0.0.1:7878"));
    let sent = |index: usize| prepare(&file.tests[index].render(&vars).unwrap()).unwrap();
    let body = |index: usize| String::from_utf8(sent(index).body.unwrap()).unwrap();
    let json_body = |index: usize| serde_json::from_str::<Value>(&body(index)).unwrap();

    let create = sent(0);
    assert_eq!(create.method.as_str(), "POST");
    assert_eq!(create.url.as_str(), "http://127.0.0.1:3000/users?notify=no");
    assert_eq!(create.headers["authorization"], "Bearer dev-token");
    assert_eq!(create.headers["content-type"], "application/json");
    assert_eq!(
        json_body(0),
        json!({ "name": "Ada", "role": "admin", "tags": ["a", "b"], "count": 3 })
    );
    assert_eq!(file.tests[0].expect.status, Some(201));

    let raw = sent(1);
    assert_eq!(raw.method.as_str(), "PUT");
    assert_eq!(raw.url.as_str(), "http://127.0.0.1:3000/users/7");
    assert_eq!(body(1), "plain text a");

    let graphql = sent(2);
    assert_eq!(graphql.method.as_str(), "POST");
    assert_eq!(
        json_body(2),
        json!({
            "query": "query Users($n: Int) {\n  users(first: $n) { id name }\n}",
            "variables": { "n": 3 }
        })
    );

    let socket = sent(3).websocket.unwrap();
    assert_eq!(socket.send, ["hello", r#"{"join":"lobby"}"#]);
    assert_eq!(socket.receive, 2);
    assert_eq!(socket.wait.as_millis(), 2000);

    let signed = sent(5);
    assert!(signed.headers.contains_key("stripe-signature"));
    assert_eq!(
        json_body(5)["webhook_url"],
        json!("http://127.0.0.1:7878/hooks/payments")
    );

    // A replayed fixture: its own method, body and headers, plus the test's.
    let replay = &file.tests[6];
    let fixture = replay.replayed.as_ref().unwrap();
    assert_eq!(fixture.path, "/hooks/payments?attempt=1");
    assert_eq!(replay.method().unwrap().as_str(), "POST");
}

#[test]
fn v1_fixtures() {
    let text = Fixture::load(&v1("fixture.toml")).unwrap();
    assert_eq!(text.method, "POST");
    assert_eq!(
        text.body_bytes().unwrap(),
        br#"{"id":"evt_001","type":"payment.succeeded"}"#
    );
    assert_eq!(text.headers["content-type"], "application/json");
    let binary = Fixture::load(&v1("fixture-binary.toml")).unwrap();
    assert_eq!(binary.body_bytes().unwrap(), [0, 1, 2, 3, 4, 5]);
}

#[test]
fn v1_cassette() {
    let cassette = Cassette::open(&v1("cassette.json"), false).unwrap();
    assert_eq!(cassette.interactions.len(), 2);
    let first = &cassette.interactions[0];
    assert_eq!(first.request.method, "POST");
    assert_eq!(first.request.url, "http://127.0.0.1:3000/users?notify=no");
    assert_eq!(first.response.status, 201);
    assert_eq!(first.response.body, r#"{"id":7,"name":"Ada"}"#);
    assert_eq!(first.webhook.as_ref().unwrap().path, "/hooks/users");
    assert_eq!(cassette.interactions[1].response.status, 200);
}

#[test]
fn v1_suite_and_collection() {
    let suite = Suite::load(&v1("smoke.suite.toml")).unwrap();
    assert_eq!(suite.name, "Smoke");
    assert_eq!(suite.run.len(), 2);
    assert_eq!(suite.env.as_deref(), Some("staging"));
    assert!(suite.bail);
    assert_eq!(suite.iterations, 2);
    assert_eq!(suite.vars["region"], json!("eu"));
    assert!(suite.data.is_some() && suite.cassette.is_some() && suite.contract.is_some());
    assert_eq!(
        hermetic::suite::load_data(&v1("data.csv")).unwrap().len(),
        2
    );

    // The folder's settings go over the collection's.
    let file = toml_collection::load_dir(&v1("collection")).unwrap();
    assert_eq!(file.tests.len(), 1);
    let list = &file.tests[0];
    assert_eq!(list.name, "users/list.toml / List");
    assert_eq!(list.headers["Accept"], "application/json");
    assert_eq!(list.headers["X-Team"], "core");
    assert_eq!(
        file.env["local"]["base_url"],
        json!("http://localhost:3000")
    );
}

/// A file can say which version it needs; an older Hermetic then says
/// so, instead of failing on a key it doesn't know.
#[test]
fn a_file_can_name_the_version_it_needs() {
    let parse = |text: &str| TestFile::parse_in(text, Path::new(""));
    let test = "[[test]]\nname = \"a\"\nurl = \"http://x\"\n";
    assert!(parse(&format!("hermetic = \"1.0\"\n{test}")).is_ok());
    assert!(parse(&format!("hermetic = \"1\"\n{test}")).is_ok());
    let err = parse(&format!("hermetic = \"99.2\"\n{test}")).unwrap_err();
    let said = format!("{err:#}");
    assert!(said.contains("needs Hermetic 99.2 or later"), "{said}");
    let err = parse(&format!("hermetic = \"soon\"\n{test}")).unwrap_err();
    assert!(format!("{err:#}").contains("like \"1.2\""), "{err:#}");
}
