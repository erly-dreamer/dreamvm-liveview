use dreamvm_liveview::{LiveEvent, heex};

#[derive(LiveEvent)]
enum Event {
    Save,
}

struct Page;

const _: () = heex!(Page, r#"<button phx-click="typo">Save</button>"#)
    .assert_events_valid::<Event>();

fn main() {}
