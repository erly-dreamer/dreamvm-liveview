use dreamvm_liveview::{heex, heex_svg};

struct Page;

fn main() {
    let _ = heex!(Page, "<.button />");
    let _ = heex_svg!(Page, "<Icons.shape />");
}
