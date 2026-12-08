//! Typed stream operations through the linked LiveView BIFs.
#![forbid(unsafe_code)]

use dreamvm::imports::{ImportError, beam_module};
use dreamvm::prelude::*;
use dreamvm_liveview::prelude::*;
use std::collections::HashMap;
use std::time::Duration;

#[derive(Assigns)]
struct Message {
    body: String,
}

impl StreamRow for Message {
    const TEMPLATE: &'static Template<Self> = heex!(Self, "<li id={@stream_dom_id}>{@body}</li>");
}

#[derive(Assigns, Debug)]
struct Chat {
    messages: LiveStream<Message>,
    r#type: LiveStream<Message>,
}

impl ComponentAssigns for Chat {
    fn template() -> &'static Template<Self> {
        ChatView::template()
    }
}

struct ChatView;

impl LiveView for ChatView {
    const NAME: &'static str = "stream_chat";
    type Assigns = Chat;
    type Event = NoEvent;
    type Info = NoInfo;
    type MountInput = ();
    type ParamsInput = ();

    fn template() -> &'static Template<Chat> {
        heex!(
            Chat,
            r#"<ul id="messages" phx-update="stream">{@messages}</ul><ul id="types" phx-update="stream">{@r#type}</ul>"#
        )
    }

    fn limits() -> Limits {
        Limits {
            rows: 1,
            bytes: 512,
            ..Limits::default()
        }
    }

    fn prepare_mount(
        params: Payload<'_>,
        _: Payload<'_>,
        _: Payload<'_>,
        ctx: &mut MountCtx<'_>,
    ) -> Result<MountDecision<Self::MountInput, Chat>, ViewError> {
        let over = params.get::<Option<String>>("over")?;
        assert_eq!(ctx.budget().row_limit(), 1);
        let row = || Message {
            body: "<hello>".into(),
        };
        let mut rows = vec![("msg-1", row())];
        if over.is_some() {
            rows.push(("msg-2", row()));
            let err = ctx
                .view_ready(chat())
                .stream(
                    Chat::MESSAGES,
                    rows.iter().map(|(id, _)| (*id, row())),
                    StreamInsert::default(),
                )
                .unwrap_err();
            assert_eq!(err, ViewError::limit("rows", 1));
        }
        // The output phase must enforce the view's limits even for a
        // standalone builder that staged effects under the host defaults.
        Ok(ViewReady::new(chat())
            .stream(Chat::MESSAGES, rows, StreamInsert::default())?
            .into())
    }

    async fn handle_event(
        event: NoEvent,
        _: Chat,
        _: &mut ViewCtx<'_>,
    ) -> Result<ViewReady<Chat>, LiveViewError> {
        match event {}
    }
}

register_live_view!(ChatView);

fn chat() -> Chat {
    Chat {
        messages: LiveStream::new(),
        r#type: LiveStream::new(),
    }
}

type Ready = (
    Atom,
    Atom,
    HashMap<Atom, Atom>,
    Vec<OwnedTerm>,
    Atom,
    u64,
    Vec<OwnedTerm>,
    Vec<OwnedTerm>,
);

#[beam_module("dreamvm_liveview")]
#[allow(clippy::too_many_arguments)]
mod view {
    #[import]
    pub(super) fn mount(
        key: String,
        params: HashMap<String, String>,
        session: HashMap<String, String>,
        connect: HashMap<String, String>,
        assigns: HashMap<String, String>,
        connected: bool,
    ) -> Ready;

    #[import]
    pub(super) fn render_dynamics_paired(
        key: String,
        assigns: HashMap<Atom, OwnedTerm>,
        track: bool,
        render_gen: u64,
    ) -> Vec<OwnedTerm>;
}

type BulkOp = (Atom, Atom, i64, Vec<(String, Vec<String>)>, Vec<OwnedTerm>);
type Descriptor = (Atom, Atom, Vec<String>, i64, i64);

#[test]
fn ready_and_paired_dynamics_keep_each_streams_identity() {
    let vm = Vm::start_blocking(VmConfig::new()).unwrap();
    let timeout = Duration::from_secs(5);
    let (tag, reply, fields, pushes, nav, generation, flashes, ops) = view::mount_blocking(
        vm.node(),
        ChatView::NAME.into(),
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
        true,
        timeout,
    )
    .unwrap();
    assert_eq!((tag, reply, nav), (atom("ready"), atom("nil"), atom("nil")));
    assert!(!fields.contains_key(&atom("streams")));
    assert!(pushes.is_empty() && flashes.is_empty());
    let [op] = &ops[..] else {
        panic!("expected one stream operation")
    };
    let (tag, name, fingerprint, rows, options) = op.decode::<BulkOp>().unwrap();
    assert_eq!((tag, name), (atom("stream"), atom("messages")));
    assert_eq!(rows, [("msg-1".into(), vec!["&lt;hello&gt;".into()])]);
    assert!(options.is_empty());
    assert_eq!(Chat::TYPE.name(), "type");

    let render = |outer, inner: HashMap<Atom, bool>| {
        let changes = HashMap::from([(atom("map"), inner)]);
        let streams = HashMap::from([(atom("__changed__"), changes)]);
        let mut assigns = HashMap::from([(atom("streams"), OwnedTerm::encode(&streams).unwrap())]);
        if let Some(outer) = outer {
            assigns.insert(atom("__changed__"), outer);
        }
        view::render_dynamics_paired_blocking(
            vm.node(),
            ChatView::NAME.into(),
            assigns,
            true,
            generation,
            timeout,
        )
        .unwrap()
    };
    let tracked = render(
        Some(OwnedTerm::encode(&HashMap::from([(atom("streams"), true)])).unwrap()),
        HashMap::from([(atom("messages"), true)]),
    );
    let descriptor = (
        atom("stream"),
        atom("messages"),
        vec!["<li".into(), ">".into(), "</li>".into()],
        fingerprint,
        0,
    );
    assert_eq!(tracked[0].decode::<Descriptor>().unwrap(), descriptor);
    assert_eq!(tracked[1].as_atom(), Some(atom("nil")));

    let untouched = render(
        Some(OwnedTerm::encode(&HashMap::<Atom, bool>::new()).unwrap()),
        HashMap::from([(atom("messages"), true)]),
    );
    assert!(
        untouched
            .iter()
            .all(|slot| slot.as_atom() == Some(atom("nil")))
    );

    for full in [None, Some(OwnedTerm::encode(&atom("nil")).unwrap())] {
        let full = render(full, HashMap::new());
        assert_eq!(full[0].decode::<Descriptor>().unwrap(), descriptor);
        assert_eq!(full[1].decode::<Descriptor>().unwrap().1, atom("type"));
    }
    assert_eq!(vm.stop_blocking(), ShutdownOutcome::Drained);
}

#[test]
fn view_limits_bound_stream_staging_and_publication() {
    let vm = Vm::start_blocking(VmConfig::new()).unwrap();
    let result = view::mount_blocking(
        vm.node(),
        ChatView::NAME.into(),
        HashMap::from([("over".into(), "true".into())]),
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
        true,
        Duration::from_secs(5),
    );
    let Err(ImportError::Raised(exception)) = result else {
        panic!("oversized stream operation must fail before publication");
    };
    assert_eq!(
        exception.reason.decode::<Atom>().unwrap(),
        atom("system_limit")
    );
    assert_eq!(vm.stop_blocking(), ShutdownOutcome::Drained);
}

#[test]
fn html_writes_empty_streams_and_rejects_nested_streams() {
    let budget = ProjectionBudget::default();
    assert_eq!(
        ChatView::template().render_html(&chat(), &budget).unwrap(),
        r#"<ul id="messages" phx-update="stream"></ul><ul id="types" phx-update="stream"></ul>"#
    );

    #[derive(Assigns)]
    struct Layout {
        chat: Component<Chat>,
    }
    let template = heex!(Layout, "<main>{@chat}</main>");
    assert_eq!(
        template.render_html(
            &Layout {
                chat: Component::new(chat())
            },
            &budget
        ),
        Err(ViewError::invalid_context()),
    );
}

#[test]
fn stream_dom_id_rejects_empty_oversized_whitespace_and_controls() {
    let oversized = "x".repeat(dreamvm_liveview::MAX_STREAM_DOM_ID_BYTES + 1);
    let mut effects = ViewEffects::default();
    for invalid in [
        "",
        "has space",
        "has\0nul",
        "has\x01ctrl",
        "has\u{00a0}nbsp",
        "has\u{0085}nel",
        &oversized,
    ] {
        assert_eq!(
            effects.stream_insert(
                Chat::MESSAGES,
                invalid,
                Message {
                    body: "hello".into()
                },
                StreamInsert::default(),
            ),
            Err(ViewError::invalid_field()),
        );
    }
    for invalid in [
        "",
        "__internal",
        "has space",
        "has\u{00a0}nbsp",
        "has\u{0085}nel",
    ] {
        assert_eq!(
            effects.stream_clear(StreamKey::<Message>::new(invalid)),
            Err(ViewError::invalid_field()),
        );
    }
}
