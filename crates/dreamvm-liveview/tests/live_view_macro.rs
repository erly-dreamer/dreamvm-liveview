//! Exercise the generated callbacks on the VM and observe the reentrant start
//! result before the scheduler decides whether to allocate an async home.
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use dreamvm::__private::core_bif::{
    CoreBifRegistration, ReentrantBifEntry, ReentrantBifSchedule, ReentrantStartOutcome,
};
use dreamvm::codec::Decode;
use dreamvm::imports::{ImportError, beam_module};
use dreamvm::prelude::{Atom, OwnedTerm, ShutdownOutcome, Vm, VmConfig, atom};
use dreamvm_liveview::prelude::*;

mod views {
    use super::*;

    // Shadow the prelude and macro names at the actual expansion site.
    type Result<T> = ::core::marker::PhantomData<T>;
    struct Ok;
    struct Err;
    #[allow(unused_macros)]
    macro_rules! vec {
        ($($token:tt)*) => {
            compile_error!("unqualified vec!")
        };
    }

    #[derive(Assigns)]
    pub(super) struct Row {
        label: String,
    }

    impl StreamRow for Row {
        const TEMPLATE: &'static Template<Self> =
            heex!(Self, "<li id={@stream_dom_id}>{@label}</li>");
    }

    #[derive(Assigns)]
    pub(super) struct Page {
        label: String,
        rows: LiveStream<Row>,
    }

    #[derive(Field)]
    pub(super) struct Params {
        label: String,
    }

    #[derive(Field)]
    pub(super) struct Session {
        suffix: Option<String>,
    }

    #[derive(Field)]
    pub(super) struct Connect {
        source: String,
    }

    #[derive(Field)]
    pub(super) struct RouteParams {
        label: String,
    }

    #[derive(LiveEvent)]
    pub(super) enum Event {
        Set { label: String },
        Reset,
    }

    #[derive(Field)]
    pub(super) enum Notice {
        Reset,
        Set { label: String },
    }

    type Callback<T, E = ViewError> = ::core::result::Result<T, E>;

    fn template() -> &'static Template<Page> {
        heex!(
            Page,
            "<main><p>{@label}</p><ul id=\"rows\" phx-update=\"stream\">{@rows}</ul></main>"
        )
    }

    fn result(page: Page, navigate: bool) -> Callback<ViewReady<Page>> {
        let row = Row {
            label: page.label.clone(),
        };
        let ready = ViewReady::new(page)
            .stream(Page::ROWS, [("row", row)], StreamInsert::default())?
            .put_flash("info", "done")?;
        let route = InternalRoute::parse("/next")?;
        if navigate {
            ready.push_navigate(route, true)
        } else {
            ready.push_patch(route, false)
        }
    }

    pub(super) struct SyncView;

    #[live_view(params = Params, session = Session, connect_params = Connect, route_params = RouteParams)]
    impl SyncView {
        pub(super) const NAME: &'static str = "macro_sync";
        type Event = Event;
        type Info = Notice;

        fn render() -> &'static Template<Page> {
            template()
        }

        fn limits() -> Limits {
            Limits {
                binary_bytes: 64,
                ..Limits::default()
            }
        }

        fn mount(
            (params, session, connect): (Params, Session, Option<Connect>),
            ctx: &mut MountCtx<'_>,
        ) -> Callback<ViewReady<Page>> {
            let source = connect
                .as_ref()
                .map_or("static", |connect| connect.source.as_str());
            ctx.put_flash("info", source)?;
            result(
                Page {
                    label: params.label + session.suffix.as_deref().unwrap_or(""),
                    rows: LiveStream::new(),
                },
                true,
            )
        }

        fn handle_params(
            input: RouteParams,
            _: InternalRoute,
            mut page: Page,
            ctx: &mut MountCtx<'_>,
        ) -> Callback<ViewReady<Page>> {
            ctx.put_flash("info", "params")?;
            page.label = label(input);
            result(page, false)
        }

        async fn handle_event(
            event: Event,
            mut page: Page,
            _: &mut ViewCtx<'_>,
        ) -> Callback<ViewReady<Page>> {
            page.label = match event {
                Event::Set { label } => label,
                Event::Reset => String::new(),
            };
            ::core::result::Result::Ok(ViewReady::new(page))
        }

        async fn handle_info(
            info: Notice,
            mut page: Page,
            _: &mut ViewCtx<'_>,
        ) -> Callback<ViewReady<Page>> {
            page.label = match info {
                Notice::Set { label } => label,
                Notice::Reset => String::new(),
            };
            ::core::result::Result::Ok(ViewReady::new(page))
        }
    }

    fn label(input: RouteParams) -> String {
        if input.label == "oversized" {
            "x".repeat(65)
        } else {
            input.label
        }
    }

    pub(super) struct AsyncView;

    #[live_view(name = "macro_async", connect_params = Connect, route_params = RouteParams)]
    impl AsyncView {
        fn render() -> &'static Template<Page> {
            template()
        }

        fn limits() -> Limits {
            SyncView::limits()
        }

        async fn mount(
            connect: Option<Connect>,
            ctx: &mut ViewCtx<'_>,
        ) -> Callback<ViewReady<Page>, LiveViewError> {
            let value = wait(ctx).await?;
            let source = connect
                .as_ref()
                .map_or("static", |connect| connect.source.as_str());
            ctx.put_flash("info", source)?;
            ::core::result::Result::Ok(result(
                Page {
                    label: value.to_string(),
                    rows: LiveStream::new(),
                },
                true,
            )?)
        }

        async fn handle_params(
            input: RouteParams,
            _: InternalRoute,
            mut page: Page,
            ctx: &mut ViewCtx<'_>,
        ) -> Callback<ViewReady<Page>, LiveViewError> {
            let value = wait(ctx).await?;
            ctx.clear_flash()?;
            let action = ctx.live_action().unwrap_or("missing").to_owned();
            ctx.put_flash("info", action)?;
            page.label = label(input) + &value.to_string();
            ::core::result::Result::Ok(result(page, false)?)
        }
    }

    pub(super) struct UnchangedView;

    #[live_view(name = "macro_unchanged")]
    impl UnchangedView {
        fn render() -> &'static Template<Page> {
            template()
        }

        fn mount(_: (), _: &MountCtx<'_>) -> Callback<ViewReady<Page>> {
            ::core::result::Result::Ok(ViewReady::new(Page {
                label: String::new(),
                rows: LiveStream::new(),
            }))
        }

        fn prepare_mount(
            _: Payload<'_>,
            _: Payload<'_>,
            _: Payload<'_>,
            ctx: &mut MountCtx<'_>,
        ) -> Callback<MountDecision<(), Page>> {
            ctx.put_flash("info", "prepared")?;
            Self::mount((), ctx).map(MountDecision::Ready)
        }

        fn prepare_params(
            params: Payload<'_>,
            _: InternalRoute,
            _: Page,
            ctx: &mut MountCtx<'_>,
        ) -> Callback<ParamsDecision<(), Page>> {
            if params.get_str("label")? == "unchanged" {
                ctx.put_flash("info", "kept")?;
            }
            ::core::result::Result::Ok(ParamsDecision::Unchanged)
        }
    }

    async fn wait(ctx: &mut ViewCtx<'_>) -> Callback<i64, LiveViewError> {
        ctx.sleep(Duration::from_millis(1)).await?;
        ::core::result::Result::Ok(ctx.apply("erlang", "abs", &[-7_i64]).await?)
    }

    pub(super) fn fingerprint() -> i64 {
        Row::TEMPLATE.fingerprint() as i64
    }

    #[test]
    fn derives_ignore_shadowed_result_variants_and_vec() {
        let _: Result<()> = ::core::marker::PhantomData;
        let _ = (Ok, Err);
        let budget = ProjectionBudget::default();
        assert!(Field::write(&Event::Reset, &budget).is_ok());
        assert!(
            Field::write(
                &Notice::Set {
                    label: "notice".into()
                },
                &budget
            )
            .is_ok()
        );
        assert!(
            Field::write(
                &Connect {
                    source: "socket".into()
                },
                &budget
            )
            .is_ok()
        );
    }
}

static SYNC_RETURNS: AtomicUsize = AtomicUsize::new(0);
static ASYNC_TASKS: AtomicUsize = AtomicUsize::new(0);

// The exported probe delegates to the production start hook and passes its
// outcome unchanged to the VM. A Parked outcome carries the task box and is
// the only path where the VM creates an AsyncFutureHome.
macro_rules! probe {
    ($function:literal, $arity:literal) => {
        inventory::submit! {
            CoreBifRegistration {
                module: "liveview_start_probe",
                function: $function,
                arity: $arity,
                base_cost: 1,
                capability: None,
                is_public: true,
                wants_process: true,
                func: dreamvm::__private::reentrant::unreachable_reentrant_bif_stub,
                reentrant: Some(ReentrantBifEntry {
                    schedule: ReentrantBifSchedule::Async,
                    start: |env, args, caller, generation, id| {
                        let entry = inventory::iter::<CoreBifRegistration>.into_iter()
                            .find(|bif| bif.module == "dreamvm_liveview" && bif.function == $function)
                            .and_then(|bif| bif.reentrant)
                            .expect("linked LiveView callback");
                        let outcome = (entry.start)(env, args, caller, generation, id)?;
                        match &outcome {
                            ReentrantStartOutcome::SyncReady(_) => &SYNC_RETURNS,
                            ReentrantStartOutcome::Parked(_) => &ASYNC_TASKS,
                        }.fetch_add(1, Ordering::Relaxed);
                        Ok(outcome)
                    },
                    error_info_module: None,
                    dev_entry_id: 0,
                }),
                native_impl: env!("CARGO_PKG_NAME"),
                origin: module_path!(),
            }
        }
    };
}

probe!("mount", 6);
probe!("handle_params", 5);

type Strings = HashMap<String, String>;
type Socket = HashMap<Atom, OwnedTerm>;
type Wire = (
    Atom,
    Atom,
    HashMap<Atom, Option<String>>,
    Vec<OwnedTerm>,
    Option<(Atom, String, bool)>,
    u64,
    Vec<OwnedTerm>,
    Vec<OwnedTerm>,
);
type StreamWire = (Atom, Atom, i64, Vec<(String, Vec<String>)>, Vec<OwnedTerm>);

#[beam_module("liveview_start_probe")]
#[allow(clippy::too_many_arguments)]
mod start_probe {
    #[import]
    pub(super) fn mount(
        key: String,
        params: Strings,
        session: Strings,
        connect: Strings,
        assigns: Socket,
        connected: bool,
    ) -> Wire;

    #[import]
    pub(super) fn handle_params(
        key: String,
        params: Strings,
        route: String,
        assigns: Socket,
        connected: bool,
    ) -> Wire;
}

#[beam_module("dreamvm_liveview")]
mod linked {
    #[import]
    pub(super) fn handle_event(
        key: String,
        event: String,
        payload: Strings,
        assigns: Socket,
    ) -> Wire;

    #[import]
    pub(super) fn handle_info(key: String, message: Socket, assigns: Socket) -> Wire;

    #[import]
    pub(super) fn render_dynamics_paired(
        key: String,
        assigns: Socket,
        track: bool,
        generation: u64,
    ) -> Vec<OwnedTerm>;
}

fn term(value: &impl dreamvm::codec::Encode) -> OwnedTerm {
    OwnedTerm::encode(value).expect("fixture term")
}

fn decode<T: for<'a> Decode<'a>>(term: &OwnedTerm) -> T {
    term.decode().expect("expected reply shape")
}

fn socket() -> Socket {
    HashMap::from([
        (atom("label"), term(&"mounted")),
        (atom("live_action"), term(&atom("edit"))),
    ])
}

fn assert_ready(wire: Wire, label: &str, navigate: bool, flashes: &[&str], clear: bool) {
    let (tag, reply, fields, pushes, nav, generation, flash, streams) = wire;
    assert_eq!((tag, reply, generation), (atom("ready"), atom("nil"), 0));
    assert_eq!(
        fields,
        HashMap::from([(atom("label"), Some(label.into())), (atom("rows"), None)])
    );
    assert!(pushes.is_empty());
    assert_eq!(
        nav,
        Some((
            atom(if navigate { "navigate" } else { "patch" }),
            "/next".into(),
            navigate
        ))
    );
    let flash = if clear {
        assert_eq!(decode::<Atom>(&flash[0]), atom("clear"));
        &flash[1..]
    } else {
        &flash
    };
    assert_eq!(
        flash
            .iter()
            .map(decode::<(String, String)>)
            .collect::<Vec<_>>(),
        flashes
            .iter()
            .map(|message| ("info".into(), (*message).into()))
            .collect::<Vec<_>>(),
    );
    let [stream] = streams.as_slice() else {
        panic!("expected one stream")
    };
    let (kind, name, fingerprint, rows, options): StreamWire = decode(stream);
    assert_eq!(
        (kind, name, fingerprint),
        (atom("stream"), atom("rows"), views::fingerprint())
    );
    assert_eq!(rows, [("row".into(), vec![label.into()])]);
    assert!(options.is_empty());
}

#[test]
fn sync_replies_bypass_async_boxes_and_async_callbacks_park() {
    let vm = Vm::start_blocking(VmConfig::new()).unwrap();
    let timeout = Duration::from_secs(5);
    let mount = |key: &str, connected, connect: Strings| {
        start_probe::mount_blocking(
            vm.node(),
            key.into(),
            Strings::from([("label".into(), "boot".into())]),
            Strings::from([("suffix".into(), "!".into())]),
            connect,
            Socket::new(),
            connected,
            timeout,
        )
    };
    let params = |key: &str, label: &str| {
        start_probe::handle_params_blocking(
            vm.node(),
            key.into(),
            Strings::from([("label".into(), label.into())]),
            "/current".into(),
            socket(),
            true,
            timeout,
        )
    };
    let connect = || Strings::from([("source".into(), "socket".into())]);

    assert_ready(
        mount(<views::SyncView as LiveView>::NAME, false, Strings::new()).unwrap(),
        "boot!",
        true,
        &["static", "done"],
        false,
    );
    assert_ready(
        mount(views::SyncView::NAME, true, connect()).unwrap(),
        "boot!",
        true,
        &["socket", "done"],
        false,
    );
    assert_ready(
        params(views::SyncView::NAME, "route").unwrap(),
        "route",
        false,
        &["params", "done"],
        false,
    );
    assert_eq!(SYNC_RETURNS.load(Ordering::Relaxed), 3);
    assert_eq!(ASYNC_TASKS.load(Ordering::Relaxed), 0);

    let prepared = mount(views::UnchangedView::NAME, false, Strings::new()).unwrap();
    assert_eq!(
        decode::<(String, String)>(&prepared.6[0]),
        ("info".into(), "prepared".into())
    );

    let (tag, reply, fields, pushes, nav, generation, flash, streams) =
        params(views::UnchangedView::NAME, "unchanged").unwrap();
    assert_eq!((tag, reply, generation), (atom("ready"), atom("nil"), 0));
    assert!(fields.is_empty() && pushes.is_empty() && nav.is_none() && streams.is_empty());
    assert_eq!(flash.len(), 1);
    assert_eq!(
        decode::<(String, String)>(&flash[0]),
        ("info".into(), "kept".into())
    );
    let without_flash = params(views::UnchangedView::NAME, "plain").unwrap();
    assert!(without_flash.2.is_empty() && without_flash.6.is_empty() && without_flash.7.is_empty());
    assert_eq!(without_flash.5, 0);
    assert_eq!(SYNC_RETURNS.load(Ordering::Relaxed), 6);
    assert_eq!(ASYNC_TASKS.load(Ordering::Relaxed), 0);

    assert_ready(
        mount(views::AsyncView::NAME, true, connect()).unwrap(),
        "7",
        true,
        &["socket", "done"],
        false,
    );
    assert_ready(
        params(views::AsyncView::NAME, "route").unwrap(),
        "route7",
        false,
        &["edit", "done"],
        true,
    );
    assert_eq!(ASYNC_TASKS.load(Ordering::Relaxed), 2);

    for key in [views::SyncView::NAME, views::AsyncView::NAME] {
        let Err(ImportError::Raised(error)) = mount(key, true, Strings::new()) else {
            panic!("connected mount requires the source field");
        };
        assert_eq!(error.reason.as_atom(), Some(atom("badarg")));

        let Err(ImportError::Raised(error)) = params(key, "oversized") else {
            panic!("the view's output limits must apply");
        };
        assert_eq!(error.reason.as_atom(), Some(atom("system_limit")));
    }

    let event = linked::handle_event_blocking(
        vm.node(),
        views::SyncView::NAME.into(),
        "set".into(),
        Strings::from([("label".into(), "event".into())]),
        socket(),
        timeout,
    )
    .unwrap();
    assert_eq!(event.2[&atom("label")].as_deref(), Some("event"));

    let info = linked::handle_info_blocking(
        vm.node(),
        views::SyncView::NAME.into(),
        Socket::from([(
            atom("__dreamvm_value__"),
            term(&(atom("set"), HashMap::from([(atom("label"), "info")]))),
        )]),
        socket(),
        timeout,
    )
    .unwrap();
    assert_eq!(info.2[&atom("label")].as_deref(), Some("info"));

    let dynamics = linked::render_dynamics_paired_blocking(
        vm.node(),
        views::SyncView::NAME.into(),
        socket(),
        false,
        info.5,
        timeout,
    )
    .unwrap();
    assert_eq!(decode::<String>(&dynamics[0]), "mounted");

    assert_eq!(vm.stop_blocking(), ShutdownOutcome::Drained);
}
