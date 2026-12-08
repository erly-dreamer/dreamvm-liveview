//! Exercise linker-safe registration through the same BIFs Phoenix calls.

#![forbid(unsafe_code)]

use std::error::Error;
use std::sync::Barrier;

use dreamvm::__private::core_bif::{
    BifErr, BifVal, CoreBifEnv, CoreBifRegistration, ReentrantStartErr, ReentrantStartOutcome,
    RegionOwnerBifExt,
};
use dreamvm::__private::core_heap::RegionOwner;
use dreamvm::__private::core_heap::binary::alloc_binary_raw;
use dreamvm::__private::core_heap::ets::EtsRegistry;
use dreamvm::__private::core_heap::flatmap::alloc_flatmap_pairs_raw;
use dreamvm::__private::core_word::{ATOM_TRUE, AtomTable, RawWord, TAG_CONS, TAG_TUPLE};
use dreamvm_core_bif::{BIF_RAW, BifCtx};
use dreamvm_liveview::prelude::*;

#[derive(Assigns)]
struct CounterAssigns {
    count: i64,
}

// These fixtures let each test pick which types reach inventory or the
// explicit table. Types can share a template while remaining distinct.
macro_rules! counter_view {
    ($view:ident, $name:literal, $template:literal) => {
        struct $view;

        impl LiveView for $view {
            const NAME: &'static str = $name;
            type Assigns = CounterAssigns;
            type Event = NoEvent;
            type Info = NoInfo;
            type MountInput = ();
            type ParamsInput = ();

            fn template() -> &'static Template<CounterAssigns> {
                heex!(CounterAssigns, $template)
            }

            fn prepare_mount(
                _: Payload<'_>,
                _: Payload<'_>,
                _: Payload<'_>,
                ctx: &mut MountCtx<'_>,
            ) -> Result<MountDecision<(), CounterAssigns>, ViewError> {
                Ok(MountDecision::Ready(
                    ctx.view_ready(CounterAssigns { count: 42 }),
                ))
            }
        }
    };
}

counter_view!(AlphaView, "explicit_alpha", "<p>{@count}</p>");
counter_view!(BetaView, "explicit_beta", "<span>{@count}</span>");
counter_view!(ConflictingAlphaView, "explicit_alpha", "<p>{@count}</p>");
counter_view!(
    ConflictingBetaView,
    "explicit_beta",
    "<span>{@count}</span>"
);
counter_view!(IntraBatchViewA, "intra_batch_only", "<p>{@count}</p>");
counter_view!(IntraBatchViewB, "intra_batch_only", "<div>{@count}</div>");
counter_view!(GammaView, "explicit_gamma_atomic", "<p>{@count}</p>");
counter_view!(
    InventoryAndExplicitView,
    "inventory_and_explicit",
    "<p>{@count}</p>"
);
counter_view!(
    InventoryConflictView,
    "inventory_and_explicit",
    "<div>{@count}</div>"
);
counter_view!(
    InventoryBatchSibling,
    "inventory_batch_sibling",
    "<p>{@count}</p>"
);
counter_view!(
    PoisonedInventoryA,
    "poisoned_inventory_name",
    "<p>{@count}</p>"
);
counter_view!(
    PoisonedInventoryB,
    "poisoned_inventory_name",
    "<span>{@count}</span>"
);
counter_view!(
    PoisonedExplicitView,
    "poisoned_inventory_name",
    "<p>{@count}</p>"
);

register_live_view!(InventoryAndExplicitView);
register_live_view!(PoisonedInventoryA);
register_live_view!(PoisonedInventoryB);

struct AttributeView;

#[live_view(name = "attribute_and_explicit")]
impl AttributeView {
    fn render() -> &'static Template<CounterAssigns> {
        heex!(CounterAssigns, "<p>{@count}</p>")
    }

    fn mount(_: (), ctx: &MountCtx<'_>) -> Result<ViewReady<CounterAssigns>, ViewError> {
        Ok(ctx.view_ready(CounterAssigns { count: 7 }))
    }
}

static ALPHA_VIEWS: &[LiveViewRegistration] = &[LiveViewRegistration::of::<AlphaView>()];
static BOTH_VIEWS: &[LiveViewRegistration] = &[
    LiveViewRegistration::of::<AlphaView>(),
    LiveViewRegistration::of::<BetaView>(),
];

fn core_liveview_bif(function: &str, arity: u32) -> &'static CoreBifRegistration {
    inventory::iter::<CoreBifRegistration>
        .into_iter()
        .find(|reg| {
            reg.module == "dreamvm_liveview" && reg.function == function && reg.arity == arity
        })
        .unwrap_or_else(|| panic!("missing dreamvm_liveview:{function}/{arity}"))
}

fn invoke_core_bif<'call>(
    ctx: &mut BifCtx<'call>,
    atoms: &AtomTable,
    ets: &EtsRegistry,
    bif: &CoreBifRegistration,
    raw_args: &[RawWord],
) -> Result<RawWord, BifErr> {
    let caller = RawWord::local_pid(0, 1, 7);
    let mut env = CoreBifEnv::with_defaults(ctx, caller, atoms, ets);
    let vals: Vec<BifVal<'call>> = raw_args
        .iter()
        .map(|&word| BifVal::from_raw_unchecked_call(BIF_RAW, word))
        .collect();
    if let Some(entry) = bif.reentrant {
        match (entry.start)(&mut env, &vals, caller, 0, entry.dev_entry_id) {
            Ok(ReentrantStartOutcome::SyncReady(raw)) => Ok(raw),
            Ok(ReentrantStartOutcome::Parked(_)) => panic!("expected a synchronous mount"),
            Err(ReentrantStartErr::Fast(err)) => Err(err),
            Err(ReentrantStartErr::Panicked(msg)) => panic!("callback panicked: {msg}"),
        }
    } else {
        (bif.func)(&mut env, &vals)
            .into_result()
            .map(|word| word.raw(BIF_RAW))
    }
}

fn template_for(name: &str) -> Result<RawWord, BifErr> {
    let atoms = AtomTable::with_bootstrap();
    let ets = EtsRegistry::new();
    let mut owner = RegionOwner::with_capacity(64, 16);
    owner
        .with_bif_ctx(|ctx| {
            let name = alloc_binary_raw(&mut ctx.heap, name.as_bytes());
            invoke_core_bif(ctx, &atoms, &ets, core_liveview_bif("template", 1), &[name])
        })
        .expect("BIF context")
        .0
}

#[test]
fn descriptor_name_and_fingerprint() {
    let reg = dreamvm_liveview::LiveViewRegistration::of::<AlphaView>();
    assert_eq!(reg.name(), "explicit_alpha");
    let (name, fingerprint) = reg.fingerprint();
    assert_eq!(name, "explicit_alpha");
    assert_ne!(fingerprint, 0);
    assert_eq!(fingerprint, AlphaView::template().fingerprint());
}

#[test]
fn descriptor_debug_shows_name() {
    let debug = format!("{:?}", LiveViewRegistration::of::<AlphaView>());
    assert!(debug.contains("explicit_alpha"), "got {debug}");
    assert!(debug.contains("LiveViewRegistration"), "got {debug}");
}

#[test]
fn descriptor_is_copy() {
    let a = LiveViewRegistration::of::<AlphaView>();
    let b = a;
    assert_eq!(a.name(), b.name());
}

#[test]
fn descriptor_const_slice() {
    const VIEWS: &[LiveViewRegistration] = &[LiveViewRegistration::of::<AlphaView>()];
    const NAME: &str = VIEWS[0].name();
    assert_eq!(VIEWS.len(), 1);
    assert_eq!(NAME, "explicit_alpha");
}

#[test]
fn register_views_succeeds_for_new_views() {
    counter_view!(NewViewA, "explicit_new_a", "<p>{@count}</p>");
    counter_view!(NewViewB, "explicit_new_b", "<p>{@count}</p>");
    static VIEWS: &[LiveViewRegistration] = &[
        LiveViewRegistration::of::<NewViewA>(),
        LiveViewRegistration::of::<NewViewB>(),
    ];
    dreamvm_liveview::register_views(VIEWS).expect("first registration");
    assert!(template_for(NewViewA::NAME).is_ok());
    assert!(template_for(NewViewB::NAME).is_ok());
}

#[test]
fn register_views_is_idempotent_for_same_type() {
    register_views(ALPHA_VIEWS).expect("first alpha");
    register_views(ALPHA_VIEWS).expect("second alpha");
}

#[test]
fn register_views_idempotent_duplicate_within_batch() {
    static VIEWS: &[LiveViewRegistration] = &[
        LiveViewRegistration::of::<BetaView>(),
        LiveViewRegistration::of::<BetaView>(),
    ];
    register_views(VIEWS).expect("two descriptors of the same type");
}

#[test]
fn register_views_empty_slice_returns_ok() {
    register_views(&[]).expect("empty slice");
}

#[test]
fn register_views_rejects_different_type_same_name_within_batch() {
    static VIEWS: &[LiveViewRegistration] = &[
        LiveViewRegistration::of::<IntraBatchViewA>(),
        LiveViewRegistration::of::<AlphaView>(),
        LiveViewRegistration::of::<IntraBatchViewB>(),
        LiveViewRegistration::of::<ConflictingAlphaView>(),
    ];
    assert_eq!(
        register_views(VIEWS),
        Err(RegistrationError::DuplicateName {
            name: "intra_batch_only"
        })
    );
    assert_eq!(template_for("intra_batch_only"), Err(BifErr::BadArg));
}

#[test]
fn register_views_rejects_different_type_same_name_across_calls() {
    register_views(ALPHA_VIEWS).expect("alpha");
    assert_eq!(
        register_views(const { &[LiveViewRegistration::of::<ConflictingAlphaView>()] }),
        Err(RegistrationError::DuplicateName {
            name: "explicit_alpha"
        })
    );
}

#[test]
fn registration_error_display_and_error_trait() {
    let err = dreamvm_liveview::RegistrationError::DuplicateName { name: "my_view" };
    let msg = err.to_string();
    assert!(msg.contains("my_view"), "got {msg}");
    assert!(msg.contains("duplicate"), "got {msg}");
    let dyn_err: &dyn Error = &err;
    assert!(dyn_err.source().is_none());
}

#[test]
fn atomic_rejection_does_not_register_valid_entries_from_failed_batch() {
    register_views(BOTH_VIEWS).expect("alpha and beta");
    static VIEWS: &[LiveViewRegistration] = &[
        LiveViewRegistration::of::<GammaView>(),
        LiveViewRegistration::of::<ConflictingBetaView>(),
        LiveViewRegistration::of::<ConflictingAlphaView>(),
    ];
    assert_eq!(
        register_views(VIEWS),
        Err(RegistrationError::DuplicateName {
            name: "explicit_beta"
        })
    );
    assert_eq!(template_for(GammaView::NAME), Err(BifErr::BadArg));
}

#[test]
fn inventory_plus_explicit_same_type_is_idempotent() {
    assert!(template_for(InventoryAndExplicitView::NAME).is_ok());
    static VIEWS: &[LiveViewRegistration] =
        &[LiveViewRegistration::of::<InventoryAndExplicitView>()];
    register_views(VIEWS).expect("same type registered via both mechanisms");
    register_views(VIEWS).expect("repeated call");
    assert!(template_for(InventoryAndExplicitView::NAME).is_ok());
}

#[test]
fn live_view_attribute_plus_explicit_same_type_is_idempotent() {
    assert!(template_for(AttributeView::NAME).is_ok());
    let views = const { &[LiveViewRegistration::of::<AttributeView>()] };
    register_views(views).expect("attribute view");
    register_views(views).expect("repeated attribute view");
}

#[test]
fn register_views_rejects_inventory_collision_with_atomic_rollback() {
    static VIEWS: &[LiveViewRegistration] = &[
        LiveViewRegistration::of::<InventoryBatchSibling>(),
        LiveViewRegistration::of::<InventoryConflictView>(),
        LiveViewRegistration::of::<PoisonedInventoryA>(),
    ];
    assert_eq!(
        register_views(VIEWS),
        Err(RegistrationError::DuplicateName {
            name: "inventory_and_explicit"
        })
    );
    assert_eq!(
        template_for(InventoryBatchSibling::NAME),
        Err(BifErr::BadArg)
    );
}

#[test]
fn register_views_rejects_poisoned_inventory_collision() {
    let expected = Err(RegistrationError::DuplicateName {
        name: "poisoned_inventory_name",
    });
    assert_eq!(
        register_views(const { &[LiveViewRegistration::of::<PoisonedExplicitView>()] }),
        expected
    );
    assert_eq!(
        register_views(const { &[LiveViewRegistration::of::<PoisonedInventoryA>()] }),
        expected
    );
    assert_eq!(template_for(PoisonedInventoryA::NAME), Err(BifErr::BadArg));
}

#[test]
fn explicitly_registered_view_is_reachable_through_template_bif() {
    register_views(ALPHA_VIEWS).expect("alpha");
    let raw = template_for(AlphaView::NAME).expect("template/1");
    assert_eq!(raw.tag(), TAG_TUPLE);
}

#[test]
fn explicitly_registered_view_round_trips_mount() {
    register_views(ALPHA_VIEWS).expect("alpha");
    let atoms = AtomTable::with_bootstrap();
    let ets = EtsRegistry::new();
    let mut owner = RegionOwner::with_capacity(256, 64);
    let (raw, _) = owner
        .with_bif_ctx(|ctx| {
            let name = alloc_binary_raw(&mut ctx.heap, AlphaView::NAME.as_bytes());
            let empty_map = alloc_flatmap_pairs_raw(&mut ctx.heap, &[]).expect("empty map");
            let connected = RawWord::atom(ATOM_TRUE);
            invoke_core_bif(
                ctx,
                &atoms,
                &ets,
                core_liveview_bif("mount", 6),
                &[name, empty_map, empty_map, empty_map, empty_map, connected],
            )
            .expect("mount/6")
        })
        .expect("BIF context");
    assert_eq!(raw.tag(), TAG_TUPLE);
}

#[test]
fn explicitly_registered_view_round_trips_render_dynamics() {
    register_views(ALPHA_VIEWS).expect("alpha");
    let atoms = AtomTable::with_bootstrap();
    let ets = EtsRegistry::new();
    let mut owner = RegionOwner::with_capacity(256, 64);
    let (raw, _) = owner
        .with_bif_ctx(|ctx| {
            let name = alloc_binary_raw(&mut ctx.heap, AlphaView::NAME.as_bytes());
            let count = (RawWord::atom(atoms.intern("count")), RawWord::small(42));
            let assigns = alloc_flatmap_pairs_raw(&mut ctx.heap, &[count]).expect("assigns");
            let track = RawWord::atom(ATOM_TRUE);
            invoke_core_bif(
                ctx,
                &atoms,
                &ets,
                core_liveview_bif("render_dynamics", 3),
                &[name, assigns, track],
            )
            .expect("render_dynamics/3")
        })
        .expect("BIF context");
    assert_eq!(raw.tag(), TAG_CONS);
}

counter_view!(RaceViewA, "race_conflict", "<p>{@count}</p>");
counter_view!(RaceViewB, "race_conflict", "<p>{@count}</p>");
counter_view!(RaceViewC, "race_conflict", "<p>{@count}</p>");
counter_view!(RaceViewD, "race_conflict", "<p>{@count}</p>");
counter_view!(RaceSiblingA, "race_sibling_a", "<p>{@count}</p>");
counter_view!(RaceSiblingB, "race_sibling_b", "<p>{@count}</p>");
counter_view!(RaceSiblingC, "race_sibling_c", "<p>{@count}</p>");
counter_view!(RaceSiblingD, "race_sibling_d", "<p>{@count}</p>");

#[test]
fn concurrent_register_views_exactly_one_wins_no_sibling_leak() {
    static BATCHES: &[&[LiveViewRegistration]] = &[
        &[
            LiveViewRegistration::of::<RaceViewA>(),
            LiveViewRegistration::of::<RaceSiblingA>(),
        ],
        &[
            LiveViewRegistration::of::<RaceViewB>(),
            LiveViewRegistration::of::<RaceSiblingB>(),
        ],
        &[
            LiveViewRegistration::of::<RaceViewC>(),
            LiveViewRegistration::of::<RaceSiblingC>(),
        ],
        &[
            LiveViewRegistration::of::<RaceViewD>(),
            LiveViewRegistration::of::<RaceSiblingD>(),
        ],
    ];

    let barrier = Barrier::new(BATCHES.len());
    let results = std::thread::scope(|scope| {
        let handles: Vec<_> = BATCHES
            .iter()
            .map(|&batch| {
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    register_views(batch)
                })
            })
            .collect();

        handles
            .into_iter()
            .map(|handle| handle.join().expect("registration thread"))
            .collect::<Vec<_>>()
    });

    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    for (batch, result) in BATCHES.iter().zip(results) {
        let sibling = template_for(batch[1].name());
        match result {
            Ok(()) => assert!(sibling.is_ok(), "winning sibling must resolve"),
            Err(err) => {
                assert_eq!(
                    err,
                    RegistrationError::DuplicateName {
                        name: "race_conflict"
                    }
                );
                assert_eq!(sibling, Err(BifErr::BadArg));
            }
        }
    }
}
