//! Runtime contracts for the LiveView authoring surface.
#![forbid(unsafe_code)]

use std::collections::HashMap;

use dreamvm::prelude::{Atom, OwnedTerm, atom};
use dreamvm_liveview::prelude::*;

#[derive(Assigns, Debug, PartialEq)]
#[assigns(beam_codec)]
struct Shared {
    name: String,
    note: Option<String>,
}

#[derive(Field, Debug, PartialEq)]
#[field(beam_codec)]
enum Info {
    Reset,
    #[field(rename = "notify")]
    Update {
        record: Shared,
        retries: Option<u32>,
    },
}

#[test]
fn shared_codec_omits_none_while_liveview_writes_nil() {
    let record = Shared {
        name: "Phoenix".into(),
        note: None,
    };
    assert_eq!(
        record.fields(&ProjectionBudget::default()).unwrap(),
        vec![("name", Value::from("Phoenix")), ("note", Value::Nil)],
    );
    let term = OwnedTerm::encode(&record).unwrap();
    let map: HashMap<Atom, String> = term.decode().unwrap();
    assert_eq!(map, HashMap::from([(atom("name"), "Phoenix".into())]));
    assert_eq!(term.decode::<Shared>().unwrap(), record);

    let info = Info::Update {
        record,
        retries: None,
    };
    let encoded = OwnedTerm::encode(&info).unwrap();
    let (tag, fields): (Atom, HashMap<Atom, OwnedTerm>) = encoded.decode().unwrap();
    assert_eq!(tag, atom("notify"));
    assert!(!fields.contains_key(&atom("retries")));
    assert_eq!(encoded.decode::<Info>().unwrap(), info);
    assert_eq!(
        OwnedTerm::encode(&Info::Reset)
            .unwrap()
            .decode::<Atom>()
            .unwrap(),
        atom("reset")
    );
}

#[test]
fn payload_literals_keep_order_and_admit_borrowed_text_under_view_limits() {
    let text = "<value>".to_owned();
    let mut visits = 0;
    let ready = ViewReady::new(())
        .reply(payload! {
            "key" => { visits += 1; 42 },
            "key" => Some(&text),
            "optional" => None::<i32>,
        })
        .unwrap();
    assert_eq!(visits, 1);
    let EventOutcome::Reply(pairs) = ready.event_reply else {
        panic!("no reply")
    };
    assert_eq!(
        pairs,
        [
            ("key".into(), Value::from(42)),
            ("key".into(), Value::from(&text)),
            ("optional".into(), Value::Nil),
        ]
    );
    assert!(ViewReady::new(()).reply(payload! {}).is_ok());

    let limits = Limits {
        binary_bytes: 4,
        ..Limits::default()
    };
    let error = ViewReady::with_limits((), limits)
        .reply(payload! { "key" => &text })
        .unwrap_err();
    assert_eq!(error.kind(), ViewErrorKind::LimitExceeded);
    assert!(error.to_string().contains("binary_bytes <= 4"));

    let error = ViewError::unknown_event_named(&format!("{}SECRET", "é".repeat(100)));
    assert_eq!(error.kind(), ViewErrorKind::UnknownEvent);
    assert!(!error.to_string().contains("SECRET"));
}

#[test]
fn keyed_values_mutate_in_place_in_their_original_order() {
    let mut rows = KeyedRows::new(vec![(RowKey::from("a"), 1), (RowKey::from("b"), 2)]).unwrap();
    *rows.get_mut(&RowKey::from("b")).unwrap() = 3;
    assert!(rows.get_mut(&RowKey::from("missing")).is_none());
    for value in rows.iter_values_mut() {
        *value += 1;
    }
    assert_eq!(
        rows.rows(),
        &[(RowKey::from("a"), 2), (RowKey::from("b"), 4)]
    );
}

#[derive(LiveEvent)]
enum Event {
    #[live_event(rename = "save-form")]
    Save,
}

#[derive(Assigns)]
struct Page {
    fragment: SafeFragment,
    body: String,
    class: ClassList,
    icon: SvgFragment,
    input_type: InputType,
    target: Target,
    placeholder: String,
}

const PAGE: &Template<Page> = heex!(
    Page,
    r##"<search><form phx-submit="save-form"><input type={@input_type} placeholder={@placeholder}><textarea>{@body}</textarea><button phx-click=save-form>Save</button></form></search><a target={@target}>Open</a><video controls></video><picture><source src="/image.webp"><img alt={@placeholder}></picture><div class={@class}>{@fragment}</div><svg><defs><symbol id="icon" viewBox="0 0 2 2"><circle r="1"/></symbol><linearGradient id="color"><stop offset="0" stop-color="red"/></linearGradient><radialGradient id="other" href="#color"/><mask id="mask"><rect width="2" height="2" fill="white"/></mask><clipPath id="clip"><rect width="2" height="2"/></clipPath></defs><use href={@icon} fill="url(#color)" mask="url(#mask)" clip-path="url(#clip)"/></svg>"##
);
const _: () = PAGE.assert_events_valid::<Event>();

#[test]
fn html5_svg_textarea_and_safe_fragments_render_with_context_checks() {
    assert_eq!(PAGE.static_events(), &["save-form"]);
    let page = Page {
        fragment: SafeFragment::unordered_list(vec![
            SafeFragment::emphasis("<user>").unwrap(),
            SafeFragment::link(InternalRoute::parse("/?a=1&b=2").unwrap(), "<link>").unwrap(),
        ])
        .unwrap(),
        body: "\n</textarea><script>alert(0)</script>".into(),
        class: ClassList::new(["one", "two"]).unwrap(),
        icon: SvgFragment::parse("#icon").unwrap(),
        input_type: InputType::Search,
        target: Target::Blank,
        placeholder: "\"<&".into(),
    };
    let render = PAGE
        .render_html(&page, &ProjectionBudget::default())
        .unwrap();
    for piece in [
        "<input type=\"search\" placeholder=\"&quot;&lt;&amp;\">",
        "<textarea>\n\n&lt;/textarea&gt;&lt;script&gt;alert(0)&lt;/script&gt;</textarea>",
        "<a target=\"_blank\">Open</a>",
        "<div class=\"one two\"><ul><li><em>&lt;user&gt;</em></li><li><a href=\"/?a=1&amp;b=2\">&lt;link&gt;</a></li></ul></div>",
        "<use href=\"#icon\" fill=\"url(#color)\"",
    ] {
        assert!(render.contains(piece), "{render}");
    }
    assert_eq!(
        heex!(Page, "<textarea>{@fragment}</textarea>")
            .render_html(&page, &ProjectionBudget::default())
            .unwrap_err()
            .kind(),
        ViewErrorKind::InvalidContext,
    );
    assert!(SvgFragment::parse("/assets/icon.svg#icon").is_err());
    assert!(ClassList::new(["two classes"]).is_err());
    assert!(SafeFragment::text("x".repeat(65_537)).is_err());
}
