use dreamvm_liveview::{heex, heex_svg};

struct Page;

fn main() {
    let _ = heex!(Page, "<p>{label}</p>");
    let _ = heex_svg!(Page, "<text>{self.label}</text>");
}
