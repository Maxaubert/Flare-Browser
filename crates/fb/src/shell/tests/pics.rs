//! Tests of `shell/pics.rs`.

use super::*;

/// The last DevTools call: its tab, number, method and parameters.
fn last(fake: &FakeWeb) -> (String, u64, String, serde_json::Value) {
    let c = fake.calls().into_iter().rev().find_map(|c| match c {
        Call::Cdp(tab, id, method, p) => Some((tab, id, method, p)),
        _ => None,
    });
    let (tab, id, method, p) = c.expect("a call");
    (tab, id, method, serde_json::from_str(&p).unwrap())
}

#[test]
fn a_cards_picture_comes_from_the_page_and_from_no_request() {
    let (mut s, fake, _) = three();
    let id = "t3".to_string();
    for t in ["t1", "t3"] {
        s.on_event(WebEvent::Url {
            tab: t.into(),
            url: "https://a.no/list".into(),
        });
        s.on_event(loaded_in(t, "https://a.no/list"));
    }
    s.suspended.insert("t1".into());
    let want = ["https://a.no/1".to_string(), "https://a.no/2".to_string()];
    s.pics_ask("chat", &want, Some(&id));
    let say = |s: &mut Shell, method: &str, v: serde_json::Value| {
        let (tab, n, m, p) = last(&fake);
        assert_eq!((tab.as_str(), m.as_str()), (id.as_str(), method));
        assert!(s.pic_answer(n, &Ok(v.to_string())));
        p
    };
    let j = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
    say(
        &mut s,
        "Page.getFrameTree",
        j(r#"{"frameTree":{"frame":{"id":"F1"}}}"#),
    );
    say(
        &mut s,
        "Page.createIsolatedWorld",
        j(r#"{"executionContextId":7}"#),
    );
    // One that nobody asked for is not taken.
    let rows = r#"{"result":{"value":[["https://a.no/1","https://cdn.no/1.webp"],["https://evil.no/","https://cdn.no/x"],["https://a.no/2","https://cdn.no/2.webp"]]}}"#;
    let p = say(&mut s, "Runtime.evaluate", j(rows));
    assert!(
        p["expression"]
            .as_str()
            .unwrap()
            .ends_with(r#"(["https://a.no/1","https://a.no/2"])"#)
    );
    say(&mut s, "Page.enable", j("{}"));
    let p = say(
        &mut s,
        "Page.getResourceContent",
        j(r#"{"base64Encoded":true,"content":"QUJD"}"#),
    );
    assert_eq!(
        (&p["url"], &p["frameId"]),
        (&j(r#""https://cdn.no/1.webp""#), &j(r#""F1""#))
    );
    // The engine does not have the second one.
    let (_, n, m, _) = last(&fake);
    assert_eq!(m, "Page.getResourceContent");
    assert!(s.pic_answer(n, &Err("No resource with given URL found".into())));
    assert_eq!(last(&fake).2, "Page.disable");
    let all = s.take_pics();
    assert_eq!(all.len(), 1);
    assert_eq!(
        (all[0].url.as_str(), all[0].data.as_str()),
        ("https://a.no/1", "QUJD")
    );
    assert!(
        !s.pic_answer(9_999_999, &Ok("{}".into())),
        "not a question here"
    );
}

#[test]
fn a_private_page_is_never_asked() {
    let (mut s, fake, _, _) = super::private::with_private(None);
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: "https://a.no/list".into(),
    });
    s.on_event(loaded_in("t1", "https://a.no/list"));
    let from = fake.calls().len();
    s.pics_ask("chat", &["https://a.no/1".to_string()], Some("p2"));
    let asked: Vec<String> = (fake.calls().into_iter().skip(from))
        .filter_map(|c| match c {
            Call::Cdp(tab, ..) => Some(tab),
            _ => None,
        })
        .collect();
    assert_eq!(asked, ["t1"]);
}
